//! Interface graphique (eframe/egui) au style « TrackWee ».
//!
//! Tout le travail lourd s'exécute sur un [`Runtime`] Tokio interne : la boucle
//! de rendu ne fait que dépiler les messages du worker et redessiner. Les
//! chaînes affichées sont localisées ici ; le reste du programme ne manipule
//! que des structures typées.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use directories::UserDirs;
use eframe::egui;
use egui::{Color32, RichText, Rounding, Stroke};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use trackwee::config::{
    absolutize, Credentials, FolderLayout, NamingScheme, OutputFormat, PipelineConfig,
    ProviderConfig,
};
use trackwee::csv_source;
use trackwee::error::{Error, Result};
use trackwee::fs_organizer;
use trackwee::ledger::{content_signature, LedgerTrack, PlaylistLedger, SyncLedger, ThumbStatus};
use trackwee::models::{Playlist, Track};
use trackwee::pipeline::{Pipeline, PipelineEvent};
use trackwee::provider::registry_from_config;
use trackwee::report::{Report, ReportSummary, TrackStatus};
use trackwee::spotify::{SpotifyClient, UserPlaylistInfo};
use trackwee::spotify_oauth;
use trackwee::youtube::YouTubeClient;

use crate::cli::{describe_error, Cli, NO_PROVIDER_HELP};
use crate::i18n::{current_lang, set_lang, tr, tr_fmt, Lang};
use crate::settings::{Settings, YouTubeSavedPlaylist};

// ---------------------------------------------------------------------------
// Palette (identique à la maquette HTML)
// ---------------------------------------------------------------------------

/// Violet de marque TrackWee (#8B5CF6).
const VIOLET: Color32 = Color32::from_rgb(0x8b, 0x5c, 0xf6);
/// Violet de survol (plus clair).
const VIOLET_HOVER: Color32 = Color32::from_rgb(0xa7, 0x8b, 0xfa);
/// Violet lisible sur fond sombre.
const VIOLET_TEXT: Color32 = Color32::from_rgb(0xc4, 0xb5, 0xfd);
const BLACK: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
/// Couleur **unique** de l'application : fond de la fenêtre, de la barre de
/// titre, des barres latérale/du bas et des écartements entre les sections.
/// Quasi noire, comme la maquette de référence.
const BASE: Color32 = Color32::from_rgb(0x0a, 0x0a, 0x0a);
/// Couleur des sections : légèrement plus claire que le fond, elles s'en
/// détachent par simple nuance de noir (aucune bordure).
const ELEVATED: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x1a);
const HIGHLIGHT: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
const MUTED: Color32 = Color32::from_rgb(0xa7, 0xa7, 0xa7);
const WHITE: Color32 = Color32::from_rgb(0xff, 0xff, 0xff);
const AMBER: Color32 = Color32::from_rgb(0xf5, 0xc0, 0x42);
const SKY: Color32 = Color32::from_rgb(0x6c, 0xc7, 0xf5);
const RED: Color32 = Color32::from_rgb(0xe8, 0x70, 0x64);

/// Dépôt du projet : ouvert depuis la page « Paramètres » et par le bouton de
/// téléchargement de la bannière (l'utilisateur y récupère la nouvelle version).
const GITHUB_URL: &str = "https://github.com/Batwee/trackwee";
/// Fichier texte de la branche `main` donnant la dernière version disponible
/// (ex. « 1.4 »). Publier une version = modifier une seule ligne, sans tag ni CI.
const VERSION_URL: &str = "https://raw.githubusercontent.com/Batwee/trackwee/main/version.txt";

/// Version **affichée** de l'application, sur deux composantes (« 1.2 ») : le
/// correctif (patch) de `Cargo.toml` reste interne et n'apparaît jamais.
const APP_VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR")
);
/// Même version, précédée de « v » pour les pastilles et libellés.
const APP_VERSION_LABEL: &str = concat!(
    "v",
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR")
);

/// Validité d'une application Spotify en mode développement : au-delà, elle doit
/// être recréée. Sert au compte à rebours affiché dans les Paramètres.
const SPOTIFY_APP_LIFETIME_DAYS: i64 = 180;
/// Seuil d'avertissement (popup) avant l'expiration de l'application Spotify.
const SPOTIFY_APP_WARN_DAYS: i64 = 10;

/// Période de la synchronisation automatique d'arrière-plan (6 heures).
#[cfg(any(target_os = "macos", target_os = "windows"))]
const AUTO_SYNC_INTERVAL_SECS: u64 = 6 * 60 * 60;

/// Écart **uniforme** entre toutes les sections, ainsi qu'avec les bords de la
/// fenêtre. La même valeur est employée partout : entre les blocs d'un panneau
/// comme entre les panneaux eux-mêmes.
const SECTION_GAP: f32 = 10.0;

/// Décalage vertical réservé à la barre de titre macOS.
///
/// Sur macOS la vue épouse toute la fenêtre (voir `configure_macos_window`) afin
/// que la barre de titre affiche les pixels de l'interface : on réserve donc la
/// hauteur des « feux tricolores » pour que le contenu ne passe pas dessous.
/// Nul ailleurs, où la barre maison occupe déjà cette place.
const TITLEBAR_INSET: f32 = if cfg!(target_os = "macos") { 28.0 } else { 0.0 };

/// Marge supérieure supplémentaire du contenu des panneaux, appliquée sur
/// toutes les plateformes pour que les premiers blocs (« TrackWee », « Pas
/// encore de fichier CSV ? »…) ne collent pas à la barre de titre.
const CONTENT_TOP_GAP: f32 = 3.0;

/// Écartement des « feux tricolores » macOS depuis le coin supérieur gauche.
///
/// Par défaut, la barre de titre native les colle au coin (≈ 9 pt à gauche, ≈ 5 pt
/// en haut), ce qui paraît trop serré. On les décale donc légèrement vers la
/// droite ([`TRAFFIC_LIGHT_DX`]) et vers le bas ([`TRAFFIC_LIGHT_DY`]).
///
/// L'origine AppKit est en bas à gauche : « descendre » un contrôle signifie
/// **diminuer** son `y`, d'où la valeur négative. Sans objet hors macOS.
#[cfg(target_os = "macos")]
const TRAFFIC_LIGHT_DX: f64 = 6.0;
#[cfg(target_os = "macos")]
const TRAFFIC_LIGHT_DY: f64 = -6.0;

/// Point en coordonnées AppKit (`NSPoint`/`CGPoint`), pour `setFrameOrigin:`.
#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
struct NSPoint {
    x: f64,
    y: f64,
}

#[cfg(target_os = "macos")]
// SAFETY: disposition mémoire identique à `CGPoint` (deux `double`).
unsafe impl objc2::encode::Encode for NSPoint {
    const ENCODING: objc2::encode::Encoding = objc2::encode::Encoding::Struct(
        "CGPoint",
        &[
            <f64 as objc2::encode::Encode>::ENCODING,
            <f64 as objc2::encode::Encode>::ENCODING,
        ],
    );
}

/// Rectangle en coordonnées AppKit (`NSRect`/`CGRect`), pour `frame`.
#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
struct NSRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[cfg(target_os = "macos")]
// SAFETY: disposition mémoire identique à `CGRect` (quatre `double`).
unsafe impl objc2::encode::Encode for NSRect {
    const ENCODING: objc2::encode::Encoding = objc2::encode::Encoding::Struct(
        "CGRect",
        &[
            <f64 as objc2::encode::Encode>::ENCODING,
            <f64 as objc2::encode::Encode>::ENCODING,
            <f64 as objc2::encode::Encode>::ENCODING,
            <f64 as objc2::encode::Encode>::ENCODING,
        ],
    );
}

/// Étapes affichées à côté de chaque piste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrackStage {
    Waiting,
    Searching,
    Downloading,
    Done,
    Uncertain,
    Failed,
}

impl TrackStage {
    fn label(self) -> &'static str {
        match self {
            TrackStage::Waiting => tr("En attente"),
            TrackStage::Searching => tr("Recherche yt-dlp"),
            TrackStage::Downloading => tr("Téléchargement"),
            // U+2714 « HEAVY CHECK MARK » : présent dans les polices embarquées
            // d'egui, contrairement à U+2713 « ✓ » qui ne s'affiche pas sur
            // macOS (glyphe absent → carré vide). Rendu identique partout.
            TrackStage::Done => tr("✔ Terminé"),
            TrackStage::Uncertain => tr("Incertain"),
            TrackStage::Failed => tr("Échec"),
        }
    }

    fn color(self) -> Color32 {
        match self {
            TrackStage::Waiting => MUTED,
            TrackStage::Searching | TrackStage::Uncertain => AMBER,
            TrackStage::Downloading => SKY,
            TrackStage::Done => VIOLET_TEXT,
            TrackStage::Failed => RED,
        }
    }

    /// Étapes en cours : affichent une animation.
    fn is_active(self) -> bool {
        matches!(self, TrackStage::Searching | TrackStage::Downloading)
    }

    fn from_status(status: TrackStatus) -> Self {
        match status {
            TrackStatus::Success => TrackStage::Done,
            TrackStatus::Uncertain => TrackStage::Uncertain,
            TrackStatus::Failed => TrackStage::Failed,
        }
    }
}

/// État du dossier d'une playlist vis-à-vis du registre de synchronisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum FolderState {
    /// Dossier réel retrouvé (root_path mémorisé, ou nom courant).
    #[default]
    Ok,
    /// Aucun dossier encore créé (premier passage).
    New,
    /// Dossier mémorisé introuvable : la synchro auto est mise en pause, aucun
    /// re-téléchargement n'est déclenché, « Relocaliser » est proposé.
    Missing,
    /// Dossier retrouvé à un autre chemin (renommé) grâce à la signature.
    Relocated,
}

/// Sous-dossier de cache des vignettes YouTube, dans le dossier de la playlist.
const THUMBNAIL_DIR: &str = ".thumbnails";

/// Une ligne du tableau : la piste plus l'état d'affichage local.
struct TrackRow {
    track: Track,
    selected: bool,
    stage: TrackStage,
    /// Chemin du fichier écrit (permet de l'ouvrir/écouter depuis l'app).
    output_path: Option<String>,
    /// Lien vers la vidéo source (permet de vérifier ce qui a été téléchargé).
    source_url: Option<String>,
    /// Re-téléchargement en cours pour cette ligne.
    busy: bool,
    /// Le fichier local porte déjà un hot cue Serato (lu directement dans le mp3).
    marked: bool,
    /// Fichier présent localement mais absent de la playlist Spotify : ajout
    /// manuel « Local / Hors sync », jamais repris par la synchronisation.
    local_untracked: bool,
    /// Fichier apparié à une piste de la playlist par ses tags internes (mp3
    /// renommé hors du nom attendu) plutôt que par son nom de fichier.
    matched_by_tag: bool,
}

impl TrackRow {
    fn from_track(track: &Track) -> Self {
        Self {
            track: track.clone(),
            selected: true,
            stage: TrackStage::Waiting,
            output_path: None,
            source_url: None,
            busy: false,
            marked: false,
            local_untracked: false,
            matched_by_tag: false,
        }
    }

    /// Ligne issue d'une playlist ouverte : les pistes déjà présentes localement
    /// restent visibles (décochées) pour pouvoir être écoutées ou remplacées.
    fn from_opened(opened: OpenedTrack) -> Self {
        let present = opened
            .output_path
            .as_deref()
            .is_some_and(|path| Path::new(path).is_file());
        let stage = if !present {
            TrackStage::Waiting
        } else if opened.status == Some(TrackStatus::Uncertain) {
            TrackStage::Uncertain
        } else {
            TrackStage::Done
        };
        Self {
            track: opened.track,
            // Seuls les titres manquants sont cochés : « Télécharger » ne reprend
            // pas les fichiers présents (remplacement via « ↻ Remplacer » ou en
            // cochant la ligne). Un fichier « Local / Hors sync » n'est jamais
            // coché : aucune synchronisation ne le concerne.
            selected: !present && !opened.local_untracked,
            stage,
            output_path: if present { opened.output_path } else { None },
            source_url: opened.source_url,
            busy: false,
            marked: present && opened.has_marker,
            local_untracked: opened.local_untracked,
            matched_by_tag: opened.matched_by_tag,
        }
    }

    /// `true` si un fichier exploitable existe pour cette piste.
    fn has_file(&self) -> bool {
        self.output_path
            .as_deref()
            .is_some_and(|path| Path::new(path).is_file())
    }
}

/// Action différée déclenchée depuis une cellule du tableau.
enum RowAction {
    /// Ouvre/écoute le fichier avec l'application système par défaut.
    Open(String),
    /// Re-télécharge et remplace le fichier de la ligne.
    Redownload(usize),
}

/// Demande de miniature YouTube à charger en tâche de fond.
struct ThumbnailRequest {
    id: String,
    url: String,
}

/// Plateforme servant à récupérer les métadonnées de la playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceKind {
    /// Spotify : API publique ou fichier CSV Exportify. Source par défaut.
    Spotify,
    /// YouTube : métadonnées lues via yt-dlp.
    Youtube,
    /// Spotify Sync : connexion BYO API en lecture seule, synchronisation des
    /// playlists du compte avec les dossiers locaux existants.
    SpotifySync,
    /// YouTube Sync : playlists sauvegardées par leur lien, vérifiées via
    /// yt-dlp et synchronisées avec un dossier local (mêmes garde-fous que
    /// Spotify Sync).
    YoutubeSync,
}

impl Default for SourceKind {
    fn default() -> Self {
        SourceKind::Spotify
    }
}

/// Étiquette du sélecteur de source (noms de marque, jamais traduits).
fn source_label(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Spotify => "Spotify",
        SourceKind::Youtube => "YouTube",
        SourceKind::SpotifySync => "Spotify Sync",
        SourceKind::YoutubeSync => "YouTube Sync",
    }
}

/// Source des métadonnées de la playlist.
enum PlaylistSource {
    /// URL, URI ou identifiant Spotify (API publique).
    Spotify(String),
    /// Lien (ou identifiant) d'une playlist YouTube (résolue via yt-dlp).
    Youtube(String),
    /// Playlist déjà résolue (CSV Exportify ou jeu de démonstration).
    Memory(Playlist),
}

/// Données d'une playlist du compte, calculées hors du fil d'interface.
struct SyncPlaylistData {
    info: UserPlaylistInfo,
    /// Nombre de fichiers audio déjà présents localement pour cette playlist.
    local_count: usize,
    /// Le dossier de sortie de la playlist existe-t-il déjà ?
    folder_exists: bool,
}

/// Piste d'une playlist ouverte : métadonnées Spotify complétées par l'état
/// local (fichier déjà téléchargé, statut lu dans le rapport d'exécution).
///
/// Les titres déjà présents dans le dossier restent affichés — décochés pour ne
/// pas être repris par « Télécharger » — afin de pouvoir être remplacés.
struct OpenedTrack {
    track: Track,
    /// Chemin du fichier s'il existe déjà localement (`None` : à télécharger).
    output_path: Option<String>,
    /// Statut du dernier rapport (`Uncertain` regroupe aussi les clips).
    status: Option<TrackStatus>,
    /// Lien vers la vidéo source, lu dans le rapport.
    source_url: Option<String>,
    /// Le fichier local porte déjà un hot cue Serato (lu dans le mp3).
    has_marker: bool,
    /// Fichier local absent de la playlist (ajout manuel « Local / Hors sync »).
    local_untracked: bool,
    /// Fichier local apparié par ses tags internes, malgré un nom de fichier
    /// différent du nom attendu (mp3 renommé hors du flux géré).
    matched_by_tag: bool,
}

/// Une ligne du tableau des playlists Spotify Sync.
struct SyncPlaylistRow {
    info: UserPlaylistInfo,
    local_count: usize,
    folder_exists: bool,
    /// État du dossier déduit du registre (dossier introuvable / déplacé).
    folder_state: FolderState,
}

/// Playlist Spotify Sync ouverte en vue détaillée (titres manquants affichés).
struct SyncOpen {
    /// Identifiant Spotify de la playlist : clé du registre et de la relocalisation.
    id: String,
    /// Nom de la playlist, tel que renvoyé par l'API.
    name: String,
    /// Nombre total de titres dans la playlist.
    total: usize,
    /// Récupération de la playlist et calcul du diff local en cours.
    loading: bool,
    /// État du dossier (introuvable → avertissement + « Relocaliser »).
    folder_state: FolderState,
}

/// Jetons d'accès nécessaires aux appels OAuth côté worker.
#[derive(Debug, Clone)]
struct SyncCreds {
    client_id: String,
    client_secret: Option<String>,
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_at: u64,
}

/// État de l'onglet « Spotify Sync » (connexion BYO API, lecture seule).
struct SpotifySyncState {
    /// Identifiant d'application saisi par l'utilisateur.
    client_id: String,
    /// Secret d'application optionnel (client confidentiel PKCE).
    client_secret: String,
    /// Affiche le secret en clair plutôt que masqué.
    reveal_secret: bool,
    /// Jeton d'accès courant (persisté pour reprendre la session au lancement).
    access_token: Option<String>,
    /// Jeton de rafraîchissement (persisté dans les réglages).
    refresh_token: Option<String>,
    /// Horodatage Unix d'expiration du jeton d'accès.
    token_expires_at: u64,
    /// Horodatage Unix d'entrée du premier identifiant d'application : point de
    /// départ du compte à rebours de validité (180 jours).
    api_created_at: Option<u64>,
    /// Identifiant d'application auquel se rapporte [`Self::api_created_at`].
    api_client_id: Option<String>,
    /// Connexion OAuth en cours (navigateur + serveur de rappel).
    connecting: bool,
    /// Jeton d'annulation de la connexion en cours.
    auth_cancel: Option<CancellationToken>,
    /// Dernière erreur de connexion.
    auth_error: Option<String>,
    /// Playlists récupérées via « Actualiser ».
    playlists: Vec<SyncPlaylistRow>,
    /// Récupération des playlists en cours.
    loading: bool,
}

impl Default for SpotifySyncState {
    fn default() -> Self {
        Self {
            client_id: String::new(),
            client_secret: String::new(),
            reveal_secret: false,
            access_token: None,
            refresh_token: None,
            token_expires_at: 0,
            api_created_at: None,
            api_client_id: None,
            connecting: false,
            auth_cancel: None,
            auth_error: None,
            playlists: Vec::new(),
            loading: false,
        }
    }
}

impl SpotifySyncState {
    /// `true` si un jeton d'accès est disponible (éventuellement à rafraîchir).
    fn is_connected(&self) -> bool {
        self.access_token.is_some() || self.refresh_token.is_some()
    }

    /// Construit les identifiants transmis aux tâches de fond.
    fn credentials(&self) -> SyncCreds {
        SyncCreds {
            client_id: self.client_id.trim().to_string(),
            client_secret: Some(self.client_secret.trim().to_string()),
            access_token: self.access_token.clone(),
            refresh_token: self.refresh_token.clone(),
            expires_at: self.token_expires_at,
        }
    }
}

/// Données d'une playlist YouTube sauvegardée, calculées hors du fil
/// d'interface (résolution du lien via yt-dlp + diff local).
struct YoutubeSyncData {
    /// Identifiant de playlist YouTube (clé du registre).
    id: String,
    /// Nom résolu (`None` si la résolution a échoué : l'ancien nom est conservé).
    name: Option<String>,
    /// Nombre total de titres dans la playlist (`0` en cas d'échec).
    total: usize,
    /// Nombre de fichiers audio déjà présents localement.
    local_count: usize,
    /// Le dossier de sortie de la playlist existe-t-il déjà ?
    folder_exists: bool,
    /// Erreur de résolution éventuelle (playlist privée, lien invalide, hors ligne…).
    error: Option<String>,
}

/// Une playlist YouTube sauvegardée, enrichie de son état local.
struct YoutubeSyncRow {
    /// Identifiant de playlist YouTube (clé du registre et du tray).
    id: String,
    /// Lien sauvegardé, re-résolu à chaque vérification.
    url: String,
    /// Nom affiché (dernier résolu via yt-dlp ; l'identifiant en attendant).
    name: String,
    /// Nombre total de titres dans la playlist.
    total: usize,
    /// Nombre de fichiers audio déjà présents localement.
    local_count: usize,
    /// Le dossier de sortie de la playlist existe-t-il déjà ?
    folder_exists: bool,
    /// État du dossier déduit du registre (introuvable / déplacé).
    folder_state: FolderState,
    /// Synchronisation d'arrière-plan activée pour cette playlist.
    activated: bool,
    /// Résolution du lien (yt-dlp) en cours pour cette playlist.
    checking: bool,
    /// Dernière erreur de vérification propre à cette playlist.
    error: Option<String>,
}

/// État de l'onglet « YouTube Sync » (playlists sauvegardées par lien).
#[derive(Default)]
struct YouTubeSyncState {
    /// Lien saisi dans le champ « Ajouter une playlist ».
    new_url: String,
    /// Une vérification (résolution) est en cours.
    loading: bool,
    /// Erreur globale de la dernière opération.
    error: Option<String>,
    /// Playlists sauvegardées.
    playlists: Vec<YoutubeSyncRow>,
}

/// Cible d'une passe de synchronisation d'arrière-plan (Spotify ou YouTube).
#[cfg(any(target_os = "macos", target_os = "windows"))]
enum SyncTarget {
    /// Playlist Spotify : résolue via l'API du compte.
    Spotify(UserPlaylistInfo),
    /// Playlist YouTube : résolue via son lien sauvegardé (yt-dlp).
    YouTube {
        id: String,
        url: String,
        name: String,
    },
}

/// Messages remontés par le worker vers l'interface.
enum WorkerMessage {
    /// Événement de progression du pipeline.
    Event(PipelineEvent),
    /// Résultat d'un re-téléchargement ciblé (remplacement d'une piste).
    TrackReplaced {
        position: u32,
        status: TrackStatus,
        path: Option<String>,
        source_url: Option<String>,
        diagnostic: Option<String>,
    },
    /// Miniature YouTube chargée (pixels RGBA prêts pour une texture egui).
    Thumbnail {
        id: String,
        size: [usize; 2],
        pixels: Vec<u8>,
    },
    /// Fin nominale : dossier de sortie et compteurs.
    Finished {
        report_dir: String,
        summary: ReportSummary,
    },
    /// Échec bloquant (métadonnées, providers, configuration…).
    Failed(String),
    /// Jeton OAuth obtenu ou rafraîchi silencieusement.
    TokenReady {
        access_token: String,
        refresh_token: Option<String>,
        expires_at: u64,
    },
    /// Échec de l'étape OAuth (connexion, rafraîchissement).
    AuthFailed(String),
    /// Playlists du compte récupérées (métadonnées seules, lecture seule).
    SyncPlaylistsLoaded(Vec<SyncPlaylistData>),
    /// Playlists YouTube sauvegardées vérifiées : nom, total et diff local.
    YouTubePlaylistsResolved(Vec<YoutubeSyncData>),
    /// Échec d'une opération YouTube Sync (ouverture, vérification globale).
    YouTubeFailed(String),
    /// Une playlist a été ouverte : ses titres (présents et manquants) sont
    /// prêts à l'affichage, accompagnés de l'état du dossier et de l'entrée de
    /// registre à mémoriser (root_path, signature, inventaire des pistes).
    SyncPlaylistOpened {
        name: String,
        total: usize,
        tracks: Vec<OpenedTrack>,
        folder_state: FolderState,
        ledger: PlaylistLedger,
    },
    /// Avancement du marquage Serato : fichiers traités sur le total.
    MarkersProgress {
        done: usize,
        total: usize,
    },
    /// Marquage Serato terminé : pistes marquées et échecs.
    MarkersDone {
        written: usize,
        failed: usize,
        /// Erreur fatale éventuelle (modèles introuvables, fichier illisible).
        error: Option<String>,
    },
    /// Top périodique : déclenche la synchronisation automatique (toutes les 6 h).
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    TrayTick,
    /// Une synchronisation automatique d'arrière-plan s'est achevée.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    AutoSyncDone {
        id: String,
        name: String,
        /// Fichiers présents localement après l'opération (`None` : inconnu, le
        /// compteur affiché est conservé — dossier introuvable, synchro en pause).
        local_count: Option<usize>,
        /// Titres effectivement téléchargés pendant cette passe.
        downloaded: usize,
        /// Message d'erreur éventuel (playlist non synchronisée).
        error: Option<String>,
    },
    /// Dernière version publiée sur GitHub (deux composantes, ex. « 1.3 »),
    /// remontée par la requête de contrôle de version au démarrage.
    ReleaseChecked(String),
}

/// État de l'application.
struct App {
    runtime: Runtime,

    url: String,
    csv_path: String,
    playlist: Option<Playlist>,
    demo: bool,
    /// Plateforme choisie pour récupérer les métadonnées (Spotify par défaut).
    source: SourceKind,

    rows: Vec<TrackRow>,
    /// Indices de lignes effectivement lancés, dans l'ordre du pipeline.
    started: Vec<usize>,

    out_dir: String,
    format: OutputFormat,
    /// Option « sans perte » (décochée par défaut : MP3 320 kbit/s).
    lossless: bool,
    concurrency: u32,
    min_score: f32,
    accept_uncertain: bool,

    /// Miniatures YouTube chargées, indexées par identifiant de vidéo.
    thumbnails: HashMap<String, egui::TextureHandle>,
    /// Identifiants de vidéos dont la miniature est déjà demandée.
    thumbnail_requests: HashSet<String>,
    dropzone_hovered: bool,
    /// Hauteur réellement mesurée du bloc « TrackWee » de la barre latérale.
    /// Elle sert à donner exactement la même hauteur à la section « Pas encore
    /// de fichier CSV ? » pour que les deux colonnes s'alignent au pixel près.
    brand_height: f32,
    /// Demande de confirmation d'arrêt du téléchargement en cours.
    confirm_stop: bool,
    /// Page « Paramètres » ouverte (langue, lien GitHub, crédits).
    settings_open: bool,
    /// Avertissement d'expiration de l'application Spotify déjà acquitté.
    api_warning_dismissed: bool,
    /// Version publiée sur GitHub plus récente que `APP_VERSION`, si connue.
    /// `None` : à jour, vérification en cours, échouée ou hors ligne.
    latest_release: Option<String>,
    /// Version de release déjà ignorée par l'utilisateur (« Ignorer ») :
    /// la bannière ne réapparaît alors pas pour cette version.
    release_dismissed: Option<String>,
    /// Onglet « Spotify Sync » : connexion BYO API et playlists du compte.
    spotify_sync: SpotifySyncState,
    /// Onglet « YouTube Sync » : playlists sauvegardées par leur lien.
    youtube_sync: YouTubeSyncState,
    /// Playlist Spotify Sync actuellement ouverte (`None` : liste des playlists).
    sync_open: Option<SyncOpen>,
    /// Registre de synchronisation (root_path, signature, inventaire) par
    /// `playlist_id` : reconnaît un dossier déplacé ou renommé sans re-télécharger.
    ledger: SyncLedger,
    /// Dossier réel de la playlist ouverte (cache des vignettes, relocalisation).
    current_output_dir: Option<String>,
    /// L'ouverture suivante d'une playlist doit enchaîner le téléchargement
    /// des titres manquants (bouton « Synchroniser » et synchro automatique).
    sync_autostart: bool,
    /// Une analyse de marqueurs Serato est en cours sur la playlist ouverte.
    markers_running: bool,
    /// Avancement du marquage en cours : fichiers déjà traités sur le total.
    markers_done: usize,
    markers_total: usize,
    /// Les playlists du compte ont déjà été chargées automatiquement pour cette
    /// session (évite de relancer une requête à chaque affichage de l'onglet).
    sync_auto_loaded: bool,
    /// Les playlists YouTube sauvegardées ont déjà été vérifiées automatiquement
    /// pour cette session (évite un yt-dlp par lien à chaque affichage).
    yt_auto_loaded: bool,

    /// Icône de zone de notification : maintient la synchronisation active
    /// lorsque la fenêtre est fermée.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    tray: Option<crate::tray::Tray>,
    /// Empreinte du dernier menu du tray construit (évite les reconstructions
    /// inutiles à chaque image).
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    tray_signature: Option<String>,
    /// Fermeture réellement demandée depuis le tray (sinon la fermeture de la
    /// fenêtre ne fait que masquer l'application).
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    tray_quit: bool,
    /// Playlists restant à synchroniser en arrière-plan, une à la fois.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    auto_sync: std::collections::VecDeque<SyncTarget>,
    /// Une synchronisation d'arrière-plan est en cours.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    auto_sync_busy: bool,
    /// Identifiants Spotify des playlists dont la synchronisation d'arrière-plan
    /// a été activée (bouton « Synchroniser » du tableau ou roue du menu de la
    /// zone de notification). Seules ces playlists figurent dans le menu du tray
    /// et sont reprises par la synchronisation automatique.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    tray_activated: HashSet<String>,

    running: bool,
    playlist_label: String,
    total: usize,
    done: usize,
    summary: Option<ReportSummary>,
    report_dir: Option<String>,
    error: Option<String>,
    toast: Option<String>,
    toast_until: f64,

    sender: mpsc::UnboundedSender<WorkerMessage>,
    receiver: mpsc::UnboundedReceiver<WorkerMessage>,
    cancel: CancellationToken,
}

impl App {
    fn new(
        cc: &eframe::CreationContext<'_>,
        runtime: Runtime,
        initial: Cli,
        settings: Settings,
    ) -> Self {
        configure_style(&cc.egui_ctx);
        install_symbol_font(&cc.egui_ctx);
        let config = initial.to_config();
        // Réglages enregistrés lors des lancements précédents ; la ligne de
        // commande reste prioritaire sur eux.
        // Sans dossier imposé en ligne de commande, on reprend celui du dernier
        // lancement, à défaut le Bureau (dans un sous-dossier portant le nom de
        // la playlist).
        let out_dir = if initial.out.is_some() {
            config.out_dir.clone()
        } else {
            settings
                .out_dir
                .as_deref()
                .map(PathBuf::from)
                .unwrap_or_else(default_output_dir)
        };
        let format = if initial.format.is_some() {
            config.format
        } else {
            settings.format.unwrap_or(config.format)
        };
        let concurrency = if initial.concurrency.is_some() {
            config.normalized_concurrency() as u32
        } else {
            settings
                .concurrency
                .unwrap_or(config.normalized_concurrency() as u32)
                .clamp(1, 8)
        };
        let (sender, receiver) = mpsc::unbounded_channel();

        // Réglages Spotify Sync (identifiants BYO et session) repris du dernier
        // lancement : la connexion survit à la fermeture de l'application.
        let spotify_sync = SpotifySyncState {
            client_id: settings.spotify_client_id.clone().unwrap_or_default(),
            client_secret: settings.spotify_client_secret.clone().unwrap_or_default(),
            refresh_token: settings.spotify_refresh_token.clone(),
            access_token: settings.spotify_access_token.clone(),
            token_expires_at: settings.spotify_token_expires_at.unwrap_or(0),
            api_created_at: settings.spotify_api_created_at,
            api_client_id: settings.spotify_api_client_id.clone(),
            ..Default::default()
        };

        // Playlists YouTube sauvegardées au lancement précédent : le lien est
        // conservé, l'état local est recalculé à la première vérification.
        let youtube_sync = YouTubeSyncState {
            playlists: settings
                .youtube_sync_playlists
                .clone()
                .unwrap_or_default()
                .into_iter()
                .map(|saved| YoutubeSyncRow {
                    name: if saved.name.is_empty() {
                        saved.id.clone()
                    } else {
                        saved.name
                    },
                    id: saved.id,
                    url: saved.url,
                    total: 0,
                    local_count: 0,
                    folder_exists: false,
                    folder_state: FolderState::New,
                    activated: saved.activated,
                    checking: false,
                    error: None,
                })
                .collect(),
            ..Default::default()
        };

        let mut app = Self {
            runtime,
            url: initial.url.clone().unwrap_or_default(),
            csv_path: String::new(),
            playlist: None,
            demo: false,
            source: match initial.source {
                Some(crate::cli::SourceArg::Youtube) => SourceKind::Youtube,
                _ => SourceKind::Spotify,
            },
            rows: Vec::new(),
            started: Vec::new(),
            out_dir: out_dir.to_string_lossy().to_string(),
            format,
            lossless: format != OutputFormat::Mp3,
            concurrency,
            min_score: config.min_match_score,
            accept_uncertain: config.accept_uncertain,
            thumbnails: HashMap::new(),
            thumbnail_requests: HashSet::new(),
            dropzone_hovered: false,
            brand_height: 0.0,
            confirm_stop: false,
            settings_open: false,
            api_warning_dismissed: false,
            latest_release: None,
            release_dismissed: settings.latest_release_dismissed.clone(),
            spotify_sync,
            youtube_sync,
            sync_open: None,
            ledger: SyncLedger::load(),
            current_output_dir: None,
            sync_autostart: false,
            markers_running: false,
            markers_done: 0,
            markers_total: 0,
            sync_auto_loaded: false,
            yt_auto_loaded: false,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            tray: None,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            tray_signature: None,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            tray_quit: false,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            auto_sync: std::collections::VecDeque::new(),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            auto_sync_busy: false,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            tray_activated: settings
                .spotify_sync_activated
                .clone()
                .unwrap_or_default()
                .into_iter()
                .collect(),
            running: false,
            playlist_label: String::new(),
            total: 0,
            done: 0,
            summary: None,
            report_dir: None,
            error: None,
            toast: None,
            toast_until: 0.0,
            sender,
            receiver,
            cancel: CancellationToken::new(),
        };

        // Un CSV fourni au lancement (`--csv`) est chargé immédiatement.
        if let Some(path) = initial.csv.clone() {
            if let Err(message) = app.load_csv(&path) {
                app.error = Some(message);
            }
        }
        // Zone de notification : l'application reste active en arrière-plan et
        // synchronise les playlists périodiquement, même fenêtre fermée.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            app.tray = crate::tray::Tray::new(cc.egui_ctx.clone());
            if app.tray.is_some() {
                let sender = app.sender.clone();
                let ctx = cc.egui_ctx.clone();
                app.runtime.spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_secs(AUTO_SYNC_INTERVAL_SECS)).await;
                        if sender.send(WorkerMessage::TrayTick).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                });
            }
        }

        // Contrôle de version **léger** : une seule requête au démarrage vers le
        // fichier `version.txt` du dépôt ; le résultat remonte par
        // `WorkerMessage::ReleaseChecked`.
        // Silencieux en cas d'échec (hors ligne, fichier absent…) : aucune gêne.
        {
            let sender = app.sender.clone();
            let ctx = cc.egui_ctx.clone();
            app.runtime.spawn(async move {
                if let Some(version) = fetch_latest_version().await {
                    let _ = sender.send(WorkerMessage::ReleaseChecked(version));
                    ctx.request_repaint();
                }
            });
        }

        // macOS : la fenêtre native existe déjà (créée par winit avant ce
        // rappel) ; on aligne sa barre de titre sur le fond de l'application.
        #[cfg(target_os = "macos")]
        configure_macos_window();
        app
    }

    /// Traduit le formulaire en configuration de pipeline.
    fn build_config(&self) -> PipelineConfig {
        // Nommage et rangement figés : une seule convention « Artiste - Titre »
        // et tous les fichiers à plat dans le dossier de sortie.
        PipelineConfig {
            out_dir: absolutize(&self.out_dir),
            format: self.format,
            naming: NamingScheme::ArtistTitle,
            layout: FolderLayout::Flat,
            concurrency: self.concurrency as usize,
            min_match_score: self.min_score,
            accept_uncertain: self.accept_uncertain,
            ..Default::default()
        }
    }

    /// Enregistre les réglages de l'interface (écriture « au mieux »).
    ///
    /// Appelé dès qu'un réglage change : les valeurs sont ainsi conservées même
    /// si l'application est fermée brutalement.
    fn save_settings(&mut self) {
        // Le compte à rebours de validité repart à l'entrée d'un nouvel
        // identifiant d'application (et s'efface s'il est vidé).
        let client_id = self.spotify_sync.client_id.trim().to_string();
        if client_id.is_empty() {
            self.spotify_sync.api_created_at = None;
            self.spotify_sync.api_client_id = None;
        } else if self.spotify_sync.api_client_id.as_deref() != Some(client_id.as_str()) {
            self.spotify_sync.api_client_id = Some(client_id);
            self.spotify_sync.api_created_at = Some(unix_now());
        }

        // Playlists activées : conservées d'un lancement à l'autre (la zone de
        // notification n'existe que sur macOS/Windows).
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let spotify_sync_activated = Some(self.tray_activated.iter().cloned().collect());
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let spotify_sync_activated = None;

        Settings {
            out_dir: Some(self.out_dir.clone()),
            format: Some(self.format),
            concurrency: Some(self.concurrency),
            lang: Some(current_lang()),
            spotify_client_id: Some(self.spotify_sync.client_id.clone()),
            spotify_client_secret: Some(self.spotify_sync.client_secret.clone()),
            spotify_refresh_token: self.spotify_sync.refresh_token.clone(),
            spotify_access_token: self.spotify_sync.access_token.clone(),
            spotify_token_expires_at: Some(self.spotify_sync.token_expires_at),
            spotify_api_created_at: self.spotify_sync.api_created_at,
            spotify_api_client_id: self.spotify_sync.api_client_id.clone(),
            spotify_sync_activated,
            youtube_sync_playlists: Some(
                self.youtube_sync
                    .playlists
                    .iter()
                    .map(|row| YouTubeSavedPlaylist {
                        id: row.id.clone(),
                        url: row.url.clone(),
                        name: row.name.clone(),
                        activated: row.activated,
                    })
                    .collect(),
            ),
            latest_release_dismissed: self.release_dismissed.clone(),
        }
        .save();
    }

    /// Chargé un CSV Exportify et met à jour l'aperçu du tableau.
    fn load_csv(&mut self, path: &Path) -> Result<String, String> {
        let playlist = csv_source::read_file(path).map_err(|error| describe_error(&error))?;
        let message = tr_fmt("{} piste(s) chargée(s).", &[&playlist.tracks.len()]);
        self.rows = playlist.tracks.iter().map(TrackRow::from_track).collect();
        self.playlist_label = playlist.name.clone();
        self.total = self.rows.len();
        self.done = 0;
        self.csv_path = path.to_string_lossy().to_string();
        self.playlist = Some(playlist);
        self.demo = false;
        self.summary = None;
        self.report_dir = None;
        self.error = None;
        Ok(message)
    }

    /// Charge la playlist de démonstration (aucun fichier requis).
    fn load_demo(&mut self) {
        let playlist = demo_playlist();
        self.rows = playlist.tracks.iter().map(TrackRow::from_track).collect();
        self.playlist_label = playlist.name.clone();
        self.total = self.rows.len();
        self.done = 0;
        self.csv_path.clear();
        self.playlist = Some(playlist);
        self.demo = true;
        self.summary = None;
        self.report_dir = None;
        self.error = None;
    }

    /// Vide l'état de chargement (bouton « Tout effacer »).
    fn clear(&mut self) {
        self.playlist = None;
        self.demo = false;
        self.rows.clear();
        self.started.clear();
        self.csv_path.clear();
        self.playlist_label.clear();
        self.total = 0;
        self.done = 0;
        self.summary = None;
        self.report_dir = None;
        self.error = None;
        self.thumbnails.clear();
        self.thumbnail_requests.clear();
    }

    /// Valide la sélection puis lance le traitement en tâche de fond.
    fn start(&mut self, ctx: &egui::Context) {
        self.error = None;
        if self.running {
            return;
        }

        // Priorité au CSV (ou démo) chargé ; sinon métadonnées récupérées
        // depuis la plateforme choisie (Spotify par défaut, ou YouTube).
        let source = if let Some(playlist) = self.playlist.clone() {
            let indices: Vec<usize> = self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, row)| row.selected)
                .map(|(index, _)| index)
                .collect();
            if indices.is_empty() {
                let message = tr("Sélectionnez au moins un titre à convertir.").to_string();
                self.error = Some(message.clone());
                self.set_toast(ctx, message);
                return;
            }

            // La playlist transmise est renumérotée : le numéro de piste interne
            // (tag) reste séquentiel même si des titres sont décochés.
            let mut filtered = playlist.clone();
            filtered.tracks = indices
                .iter()
                .enumerate()
                .map(|(offset, index)| {
                    let mut track = playlist.tracks[*index].clone();
                    track.position = offset as u32 + 1;
                    track
                })
                .collect();
            self.started = indices;
            PlaylistSource::Memory(filtered)
        } else if !self.url.trim().is_empty() {
            self.started.clear();
            let url = self.url.trim().to_string();
            match self.source {
                SourceKind::Youtube => PlaylistSource::Youtube(url),
                SourceKind::Spotify | SourceKind::SpotifySync | SourceKind::YoutubeSync => {
                    PlaylistSource::Spotify(url)
                }
            }
        } else {
            let message = match self.source {
                SourceKind::Youtube => tr("Collez le lien d'une playlist YouTube pour commencer."),
                SourceKind::Spotify | SourceKind::SpotifySync | SourceKind::YoutubeSync => {
                    tr("Déposez un fichier CSV Exportify ou renseignez une URL Spotify.")
                }
            };
            self.error = Some(message.to_string());
            self.set_toast(ctx, message);
            return;
        };

        let config = self.build_config();
        if let Err(error) = config.validate() {
            let message = describe_error(&error);
            self.error = Some(message.clone());
            self.set_toast(ctx, message);
            return;
        }

        for row in &mut self.rows {
            if row.selected {
                row.stage = TrackStage::Waiting;
            }
        }
        // La progression part des fichiers déjà présents (0 pour un CSV neuf) :
        // la barre n'atteint 100 % que lorsque toute la playlist est en local.
        self.done = self.rows.iter().filter(|row| row.has_file()).count();
        self.summary = None;
        self.report_dir = None;
        self.running = true;
        self.cancel = CancellationToken::new();

        let sender = self.sender.clone();
        let cancel = self.cancel.clone();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let outcome = run_job(source, config, cancel, sender.clone()).await;
            let _ = sender.send(outcome);
            ctx.request_repaint();
        });
    }

    /// Dépile les messages du worker.
    fn drain(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.receiver.try_recv() {
            match message {
                WorkerMessage::Event(event) => self.apply_event(event),
                WorkerMessage::TrackReplaced {
                    position,
                    status,
                    path,
                    source_url,
                    diagnostic,
                } => {
                    if let Some(index) = self.row_index_by_position(position) {
                        let row = &mut self.rows[index];
                        row.busy = false;
                        row.stage = TrackStage::from_status(status);
                        if path.is_some() {
                            row.output_path = path;
                        }
                        if source_url.is_some() {
                            row.source_url = source_url;
                        }
                        let message = match status {
                            TrackStatus::Success => tr("Piste remplacée.").to_string(),
                            TrackStatus::Uncertain => {
                                tr("Piste remplacée (source non officielle).").to_string()
                            }
                            TrackStatus::Failed => diagnostic
                                .unwrap_or_else(|| tr("Le remplacement a échoué.").to_string()),
                        };
                        self.set_toast(ctx, message);
                    }
                }
                WorkerMessage::Thumbnail { id, size, pixels } => {
                    let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
                    let texture = ctx.load_texture(
                        format!("thumb-{id}"),
                        image,
                        egui::TextureOptions {
                            magnification: egui::TextureFilter::Linear,
                            minification: egui::TextureFilter::Linear,
                            wrap_mode: egui::TextureWrapMode::ClampToEdge,
                            mipmap_mode: None,
                        },
                    );
                    self.thumbnails.insert(id, texture);
                }
                WorkerMessage::Finished {
                    report_dir,
                    summary,
                } => {
                    self.running = false;
                    self.report_dir = Some(report_dir);
                    self.summary = Some(summary);
                    self.set_toast(
                        ctx,
                        tr_fmt(
                            "Terminé : {} réussi(s), {} incertain(s), {} échec(s).",
                            &[&summary.success, &summary.uncertain, &summary.failed],
                        ),
                    );
                }
                WorkerMessage::Failed(message) => {
                    self.running = false;
                    for row in &mut self.rows {
                        if row.stage.is_active() {
                            row.stage = TrackStage::Waiting;
                        }
                    }
                    self.error = Some(message.clone());
                    self.set_toast(ctx, message);
                }
                WorkerMessage::TokenReady {
                    access_token,
                    refresh_token,
                    expires_at,
                } => {
                    self.spotify_sync.access_token = Some(access_token);
                    if refresh_token.is_some() {
                        self.spotify_sync.refresh_token = refresh_token;
                    }
                    self.spotify_sync.token_expires_at = expires_at;
                    self.spotify_sync.connecting = false;
                    self.spotify_sync.auth_cancel = None;
                    self.spotify_sync.auth_error = None;
                    // Nouvelle connexion : l'onglet rechargera la liste du compte.
                    self.sync_auto_loaded = false;
                    self.save_settings();
                    self.set_toast(ctx, tr("Connexion Spotify réussie."));
                }
                WorkerMessage::AuthFailed(message) => {
                    self.spotify_sync.connecting = false;
                    self.spotify_sync.auth_cancel = None;
                    self.spotify_sync.loading = false;
                    // Une ouverture de playlist qui échoue ne doit pas laisser
                    // la vue détaillée bloquée sur « Chargement… ».
                    if let Some(open) = self.sync_open.as_mut() {
                        open.loading = false;
                    }
                    // Message vide : annulation volontaire, aucune erreur à afficher.
                    if !message.is_empty() {
                        self.spotify_sync.auth_error = Some(message.clone());
                        self.set_toast(ctx, message);
                    }
                }
                WorkerMessage::SyncPlaylistsLoaded(data) => {
                    self.spotify_sync.loading = false;
                    let states: Vec<FolderState> = data
                        .iter()
                        .map(|entry| self.folder_state_for(&entry.info.id, &entry.info.name))
                        .collect();
                    self.spotify_sync.playlists = data
                        .into_iter()
                        .zip(states)
                        .map(|(entry, folder_state)| SyncPlaylistRow {
                            info: entry.info,
                            local_count: entry.local_count,
                            folder_exists: entry.folder_exists,
                            folder_state,
                        })
                        .collect();
                    let count = self.spotify_sync.playlists.len();
                    self.set_toast(
                        ctx,
                        tr_fmt("{} playlist(s) récupérée(s).", &[&count]),
                    );
                }
                WorkerMessage::YouTubePlaylistsResolved(data) => {
                    self.youtube_sync.loading = false;
                    for entry in data {
                        // Nom effectif : le nouveau, sinon celui déjà affiché
                        // (une résolution en échec ne doit pas effacer le nom).
                        let effective_name = entry.name.clone().or_else(|| {
                            self.youtube_sync
                                .playlists
                                .iter()
                                .find(|row| row.id == entry.id)
                                .map(|row| row.name.clone())
                        });
                        let state = self.folder_state_for(
                            &entry.id,
                            effective_name.as_deref().unwrap_or_default(),
                        );
                        if let Some(row) = self
                            .youtube_sync
                            .playlists
                            .iter_mut()
                            .find(|row| row.id == entry.id)
                        {
                            row.checking = false;
                            if let Some(name) = entry.name {
                                row.name = name;
                            }
                            row.total = entry.total;
                            row.local_count = entry.local_count;
                            row.folder_exists = entry.folder_exists;
                            row.error = entry.error;
                            row.folder_state = state;
                        }
                    }
                }
                WorkerMessage::YouTubeFailed(message) => {
                    self.youtube_sync.loading = false;
                    for row in &mut self.youtube_sync.playlists {
                        row.checking = false;
                    }
                    if let Some(open) = self.sync_open.as_mut() {
                        open.loading = false;
                    }
                    self.youtube_sync.error = Some(message.clone());
                    self.set_toast(ctx, message);
                }
                WorkerMessage::SyncPlaylistOpened {
                    name,
                    total,
                    tracks,
                    folder_state,
                    ledger,
                } => {
                    // La playlist ouverte devient la liste affichée : tous ses
                    // titres, avec leur état local (présent / à télécharger).
                    if let Some(open) = self.sync_open.as_mut() {
                        open.name = name.clone();
                        open.total = total;
                        open.loading = false;
                        open.folder_state = folder_state;
                    }
                    // Dossier réel + inventaire mémorisés : un dossier renommé ou
                    // déplacé sera reconnu au prochain passage (aucun re-téléchargement).
                    self.current_output_dir = Some(ledger.root_path.clone());
                    self.ledger.upsert(ledger);
                    self.ledger.save();
                    self.playlist_label = name.clone();
                    let playlist = Playlist {
                        name,
                        declared_track_count: Some(total as u32),
                        tracks: tracks.iter().map(|opened| opened.track.clone()).collect(),
                        ..Default::default()
                    };
                    self.playlist = Some(playlist);
                    self.rows = tracks.into_iter().map(TrackRow::from_opened).collect();
                    self.started.clear();
                    // La progression part des fichiers déjà présents : la barre
                    // n'atteint 100 % qu'une fois toute la playlist en local.
                    self.total = self.rows.len();
                    self.done = self.rows.iter().filter(|row| row.has_file()).count();
                    self.summary = None;
                    // Bouton « Synchroniser » : enchaîne le téléchargement des
                    // seuls titres manquants dès que le diff local est connu.
                    // Dossier introuvable : la synchro est mise en pause par
                    // sécurité (aucun re-téléchargement, « Relocaliser » proposé).
                    if std::mem::take(&mut self.sync_autostart)
                        && folder_state != FolderState::Missing
                        && self.rows.iter().any(|row| row.selected)
                    {
                        self.start(ctx);
                    }
                }
                WorkerMessage::MarkersProgress { done, total } => {
                    self.markers_done = done;
                    self.markers_total = total;
                }
                WorkerMessage::MarkersDone {
                    written,
                    failed,
                    error,
                } => {
                    self.markers_running = false;
                    self.markers_done = 0;
                    self.markers_total = 0;
                    // Marquage réussi sur toute la sélection : les lignes locales
                    // portent désormais un hot cue (le bouton passe à « Recalculer »).
                    if error.is_none() && failed == 0 && written > 0 {
                        for row in &mut self.rows {
                            if row.has_file() {
                                row.marked = true;
                            }
                        }
                    }
                    let message = match error {
                        Some(detail) => tr_fmt("Marqueur : {}", &[&detail]),
                        None if failed == 0 => {
                            tr_fmt("Marqueur : {} piste(s) marquée(s).", &[&written])
                        }
                        None => tr_fmt(
                            "Marqueur : {} piste(s) marquée(s), {} échec(s).",
                            &[&written, &failed],
                        ),
                    };
                    self.set_toast(ctx, message);
                }
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                WorkerMessage::TrayTick => {
                    self.start_auto_sync(ctx);
                }
                #[cfg(any(target_os = "macos", target_os = "windows"))]
                WorkerMessage::AutoSyncDone {
                    id,
                    name,
                    local_count,
                    downloaded,
                    error,
                } => {
                    self.auto_sync_busy = false;
                    if let Some(local_count) = local_count {
                        if let Some(row) = self
                            .spotify_sync
                            .playlists
                            .iter_mut()
                            .find(|row| row.info.id == id)
                        {
                            row.local_count = local_count;
                        } else if let Some(row) = self
                            .youtube_sync
                            .playlists
                            .iter_mut()
                            .find(|row| row.id == id)
                        {
                            row.local_count = local_count;
                        }
                    }
                    if let Some(message) = error {
                        self.set_toast(ctx, message);
                    } else if downloaded > 0 {
                        self.set_toast(
                            ctx,
                            tr_fmt(
                                "{} : {} titre(s) récupéré(s) en arrière-plan.",
                                &[&name, &downloaded],
                            ),
                        );
                    }
                    // Passe à la playlist suivante de la file, s'il en reste.
                    self.advance_auto_sync(ctx);
                }
                WorkerMessage::ReleaseChecked(version) => {
                    // Seule une version strictement plus récente mérite la
                    // bannière ; une réponse en retard après un « Ignorer » est
                    // naturellement filtrée à l'affichage.
                    if is_newer_version(&version, APP_VERSION) {
                        self.latest_release = Some(version);
                    }
                }
            }
        }
    }

    fn apply_event(&mut self, event: PipelineEvent) {
        match event {
            PipelineEvent::PlaylistResolved { name, total } => {
                self.playlist_label = name;
                self.total = total;
                self.ensure_rows(total);
            }
            PipelineEvent::TrackStarted { position, title } => {
                if let Some(index) = self.row_slot(position) {
                    let row = &mut self.rows[index];
                    if row.track.title.is_empty() {
                        row.track.title = title;
                    }
                    row.stage = TrackStage::Searching;
                }
            }
            PipelineEvent::TrackResolved { position, .. } => {
                if let Some(index) = self.row_slot(position) {
                    self.rows[index].stage = TrackStage::Downloading;
                }
            }
            PipelineEvent::TrackAvailable { position, path } => {
                // Fichier téléchargé et publié : il est déjà écoutable. On
                // l'expose tout de suite (bouton « ▶ Écouter ») sans attendre
                // la fin du taggage signalée par `TrackFinished`.
                if let Some(index) = self.row_slot(position) {
                    let row = &mut self.rows[index];
                    row.stage = TrackStage::Done;
                    row.output_path = Some(path.to_string_lossy().to_string());
                }
            }
            PipelineEvent::TrackFinished {
                position,
                status,
                path,
                source_url,
                ..
            } => {
                self.done += 1;
                if let Some(index) = self.row_slot(position) {
                    let row = &mut self.rows[index];
                    row.stage = TrackStage::from_status(status);
                    if path.is_some() {
                        row.output_path = path.map(|path| path.to_string_lossy().to_string());
                    }
                    if source_url.is_some() {
                        row.source_url = source_url;
                    }
                }
            }
            PipelineEvent::ReportWritten { .. } => {}
        }
    }

    /// Traduit une position du pipeline en indice de ligne affichée.
    fn row_slot(&self, position: u32) -> Option<usize> {
        let offset = (position as usize).checked_sub(1)?;
        if self.started.is_empty() {
            (offset < self.rows.len()).then_some(offset)
        } else {
            self.started.get(offset).copied()
        }
    }

    /// Complète le tableau lorsque le nombre de pistes est connu tardivement.
    fn ensure_rows(&mut self, total: usize) {
        while self.rows.len() < total {
            let position = self.rows.len() as u32 + 1;
            let track = Track {
                position,
                ..Default::default()
            };
            self.rows.push(TrackRow::from_track(&track));
        }
    }

    /// Indice de la ligne correspondant à une position de piste d'origine.
    fn row_index_by_position(&self, position: u32) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| row.track.position == position)
    }

    fn set_toast(&mut self, ctx: &egui::Context, message: impl Into<String>) {
        self.toast = Some(message.into());
        self.toast_until = ctx.input(|input| input.time) + 5.0;
    }

    fn selected_rows(&self) -> impl Iterator<Item = &TrackRow> {
        self.rows.iter().filter(|row| row.selected)
    }

    // ----- Barre de titre personnalisée (Windows/Linux) -------------------

    /// Barre de titre dessinée par l'application.
    ///
    /// Employée uniquement là où la fenêtre est **sans** décorations natives
    /// (Windows, Linux) : sur macOS, le système fournit sa propre barre de titre
    /// (voir [`run`]). Gère le déplacement (glisser), l'agrandissement
    /// (double-clic) et les trois boutons système réduire / agrandir / fermer.
    fn title_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let bar = ui.max_rect();
        let painter = ui.painter().clone();

        // Boutons alignés à droite, dans l'ordre Windows : réduire, agrandir,
        // puis **fermer tout à droite**. Chaque bouton occupe une cellule de
        // largeur fixe, qui seule définit la zone cliquable.
        let cell = 46.0;
        let order = [
            WindowAction::Minimize,
            WindowAction::Maximize,
            WindowAction::Close,
        ];
        let left = bar.right() - cell * order.len() as f32;
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));

        for (index, action) in order.iter().enumerate() {
            let rect = egui::Rect::from_min_max(
                egui::pos2(left + cell * index as f32, bar.top()),
                egui::pos2(left + cell * (index + 1) as f32, bar.bottom()),
            );
            let response =
                ui.interact(rect, ui.id().with(("window_button", index)), egui::Sense::click());
            let hovered = response.hovered();

            if hovered {
                let fill = if *action == WindowAction::Close {
                    Color32::from_rgb(0xc4, 0x2b, 0x1c)
                } else {
                    HIGHLIGHT
                };
                painter.rect_filled(rect, 0.0, fill);
            }
            paint_window_glyph(
                &painter,
                rect,
                *action,
                if hovered { WHITE } else { MUTED },
                maximized,
            );

            if hovered {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
            }
            if response.clicked() {
                match action {
                    WindowAction::Minimize => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                    WindowAction::Maximize => toggle_maximized(ctx),
                    WindowAction::Close => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            }
        }

        // Titre + zone de déplacement, à gauche des boutons.
        let title_rect = egui::Rect::from_min_max(
            egui::pos2(bar.left(), bar.top()),
            egui::pos2(left, bar.bottom()),
        );
        painter.text(
            egui::pos2(title_rect.left() + 12.0, title_rect.center().y),
            egui::Align2::LEFT_CENTER,
            "TrackWee",
            egui::FontId::proportional(12.5),
            MUTED,
        );

        let drag = ui.interact(
            title_rect,
            ui.id().with("title_drag"),
            egui::Sense::click_and_drag(),
        );
        if drag.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            toggle_maximized(ctx);
        }
    }

    // ----- Barre latérale -------------------------------------------------

    fn sidebar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                uniform_section_spacing(ui);
                self.brand_card(ui);
                // Bannière « nouvelle version » : insérée **entre** le bloc de
                // marque et les réglages d'export, et masquée si à jour.
                self.release_banner(ui);
                self.settings_card(ui, ctx);
                // Entrée vers la page « Paramètres » (langue, lien GitHub,
                // crédits), placée sous les réglages d'export.
                if styled_button(ui, tr("Paramètres"), GHOST_BUTTON, true).clicked() {
                    self.settings_open = true;
                }
            });
    }

    fn brand_card(&mut self, ui: &mut egui::Ui) {
        let frame = section_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("TrackWee").size(21.0).strong().color(WHITE));
                    ui.label(
                        RichText::new("Spotify • YouTube • Audio • Rust")
                            .size(11.0)
                            .color(MUTED),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Schéma de version à deux composantes : le correctif (patch)
                    // de `Cargo.toml` reste interne et n'est jamais affiché.
                    badge(ui, APP_VERSION_LABEL, VIOLET);
                });
            });
        });
        // La barre latérale est dessinée avant le panneau central : la hauteur
        // mesurée ici est donc déjà disponible pour la section « Pas encore de
        // fichier CSV ? », qui s'aligne ainsi exactement sur ce bloc.
        self.brand_height = frame.response.rect.height();
    }

    /// Bannière compacte signalant une release GitHub plus récente que celle de
    /// l'application.
    ///
    /// Affichée uniquement si une version plus récente est connue et que
    /// l'utilisateur ne l'a pas déjà ignorée : elle propose un lien direct vers
    /// la page de téléchargement, un bouton « Ignorer » (mémorisé) et un rappel
    /// de supprimer l'ancienne version installée.
    fn release_banner(&mut self, ui: &mut egui::Ui) {
        let Some(latest) = self.latest_release.clone() else {
            return;
        };
        if self.release_dismissed.as_deref() == Some(latest.as_str()) {
            return;
        }

        let mut dismiss = false;
        section_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(tr("Nouvelle version disponible"))
                            .size(13.0)
                            .strong()
                            .color(WHITE),
                    );
                    ui.label(
                        RichText::new(tr_fmt("TrackWee {} est disponible sur GitHub.", &[&latest]))
                            .size(11.0)
                            .color(AMBER),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    badge(ui, &format!("v{latest}"), AMBER);
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if styled_button(
                    ui,
                    &tr_fmt("Télécharger la v{}", &[&latest]),
                    PRIMARY_BUTTON,
                    true,
                )
                .clicked()
                {
                    open_url(GITHUB_URL);
                }
                if styled_button(ui, tr("Ignorer"), GHOST_BUTTON, true).clicked() {
                    dismiss = true;
                }
            });
            ui.add_space(8.0);
            ui.label(
                RichText::new(tr(
                    "Pensez à supprimer l'ancienne version (.exe ou TrackWee.app) après l'installation.",
                ))
                .size(10.0)
                .color(MUTED),
            );
        });

        if dismiss {
            self.release_dismissed = Some(latest);
            self.save_settings();
        }
    }

    fn settings_card(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Tout changement de réglage est enregistré à la fin de la carte, une
        // seule écriture disque par image où l'utilisateur agit.
        let mut changed = false;
        card(ui, |ui| {
            ui.label(
                RichText::new(tr("Paramètres d'export"))
                    .size(14.0)
                    .strong()
                    .color(WHITE),
            );
            ui.add_space(8.0);

            ui.label(RichText::new(tr("Dossier de sortie")).size(11.0).color(MUTED));
            ui.horizontal(|ui| {
                // Le bouton est posé **en premier**, depuis la droite : le champ
                // ne prend ensuite que la place restante. La rangée ne peut donc
                // jamais déborder de la section — un débordement rognerait les
                // congés droits du cadre (qui paraîtraient alors carrés).
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if styled_button(ui, tr("Changer"), GHOST_BUTTON, !self.running).clicked() {
                        if let Some(dir) = rfd::FileDialog::new()
                            .set_directory(&self.out_dir)
                            .pick_folder()
                        {
                            self.out_dir = dir.to_string_lossy().to_string();
                            changed = true;
                        }
                    }
                    if ui
                        .add_enabled(
                            !self.running,
                            egui::TextEdit::singleline(&mut self.out_dir)
                                .desired_width(ui.available_width())
                                .font(egui::TextStyle::Small),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                });
            });

            ui.add_space(10.0);
            ui.label(RichText::new(tr("Format de fichier")).size(11.0).color(MUTED));
            ui.label(
                RichText::new("MP3 • 320 kbit/s")
                    .size(12.0)
                    .strong()
                    .color(WHITE),
            );
            ui.add_space(4.0);
            if ui
                .add_enabled(
                    !self.running,
                    egui::Checkbox::new(
                        &mut self.lossless,
                        tr("Variante sans perte (WAV / FLAC)"),
                    ),
                )
                .changed()
            {
                self.format = if self.lossless {
                    OutputFormat::Flac
                } else {
                    OutputFormat::Mp3
                };
                changed = true;
            }
            if self.lossless {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!self.running, |ui| {
                        let flac = ui
                            .selectable_value(&mut self.format, OutputFormat::Flac, "FLAC")
                            .changed();
                        let wav = ui
                            .selectable_value(&mut self.format, OutputFormat::Wav, "WAV")
                            .changed();
                        if flac || wav {
                            changed = true;
                        }
                    });
                });
            }

            ui.add_space(8.0);
            egui::Frame::none()
                .fill(BLACK.gamma_multiply(0.45))
                .rounding(Rounding::same(6.0))
                .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(tr_fmt(
                            "Artiste - Titre.{}",
                            &[&self.format.external_audio_format()],
                        ))
                        .size(11.0)
                        .monospace()
                        .color(MUTED),
                    );
                });

            ui.add_space(6.0);
            ui.collapsing(tr("Options avancées"), |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr("Workers")).size(11.0).color(MUTED));
                    if ui
                        .add_enabled(
                            !self.running,
                            egui::Slider::new(&mut self.concurrency, 1..=8).show_value(true),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.add_space(4.0);
                ui.add_enabled_ui(!self.running, |ui| {
                    if ui
                        .checkbox(&mut self.accept_uncertain, tr("Accepter les incertains"))
                        .changed()
                    {
                        changed = true;
                    }
                });
            });

            let _ = ctx;
        });

        if changed {
            self.save_settings();
        }
    }

    // ----- Zone principale ------------------------------------------------

    fn main_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Aucun défilement à ce niveau : les sections s'empilent de façon
        // statique. Seule la section du tableau (rendue plus bas) défile, et
        // elle occupe toute la hauteur restante.
        uniform_section_spacing(ui);
        self.exportify_step(ui);
        // Accès à la synchronisation d'arrière-plan, juste sous la section
        // « Source de la playlist » (un par plateforme).
        self.sync_entry(ui);

        // La bannière d'erreur est placée **avant** le tableau : celui-ci
        // absorbant toute la hauteur restante, elle serait sinon repoussée
        // sous le bord de la fenêtre.
        if let Some(error) = self.error.clone() {
            egui::Frame::none()
                .fill(RED.gamma_multiply(0.12))
                .rounding(Rounding::same(8.0))
                .inner_margin(egui::Margin::same(12.0))
                .show(ui, |ui| {
                    ui.label(RichText::new(error).size(12.0).color(RED));
                });
        }

        // Onglet « Spotify Sync » : panneau dédié (connexion BYO API, playlists
        // du compte, diff local et téléchargement des manquants).
        if self.source == SourceKind::SpotifySync {
            // À la première ouverture de l'onglet, les playlists sont chargées
            // automatiquement : la liste s'affiche sans passer par « Actualiser ».
            self.maybe_autoload_sync_playlists(ctx);
            self.spotify_sync_body(ui, ctx);
            return;
        }

        // Onglet « YouTube Sync » : playlists sauvegardées par lien (mêmes vues
        // et mêmes garde-fous que Spotify Sync : dossier lié, diff local,
        // téléchargement des nouveautés, jamais de suppression automatique).
        if self.source == SourceKind::YoutubeSync {
            self.maybe_autoload_youtube_playlists(ctx);
            if self.sync_open.is_some() {
                self.spotify_sync_detail(ui, ctx);
            } else {
                self.youtube_sync_table(ui, ctx);
            }
            return;
        }

        if self.rows.is_empty() {
            // Aucune playlist : les boutons de chargement sont placés
            // juste au-dessus de la zone de dépôt.
            self.csv_actions(ui, ctx);
            self.dropzone(ui);
        } else {
            // Playlist chargée : la zone de dépôt laisse place à la liste
            // des fichiers téléchargés et à leurs actions.
            self.playlist_card(ui);
            self.progress(ui);
            self.track_table(ui, ctx);
        }
    }

    // ----- Onglet « Spotify Sync » (BYO API, lecture seule) ----------------

    /// Contenu de l'onglet : liste des playlists du compte, ou vue détaillée
    /// d'une playlist ouverte (titres manquants + téléchargement). La connexion
    /// BYO API se règle depuis la page « Paramètres ».
    fn spotify_sync_body(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        if self.sync_open.is_some() {
            self.spotify_sync_detail(ui, ctx);
        } else {
            self.spotify_sync_table(ui, ctx);
        }
    }

    /// Vue détaillée d'une playlist : en-tête (retour + compteurs), progression
    /// et tableau des titres manquants (mêmes composants que les autres écrans).
    fn spotify_sync_detail(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (name, total, loading, folder_state) = match self.sync_open.as_ref() {
            Some(open) => (open.name.clone(), open.total, open.loading, open.folder_state),
            None => return,
        };
        let running = self.running;
        // Nombre de titres réellement à télécharger (les fichiers déjà présents
        // restent affichés mais ne comptent pas comme manquants).
        let to_download = self.rows.iter().filter(|row| !row.has_file()).count();
        // Titres dont le mp3 porte déjà un hot cue Serato (lu dans le fichier).
        let marked_count = self.rows.iter().filter(|row| row.marked).count();
        let total_rows = self.rows.len();
        let mut back = false;
        let mut markers = false;
        // Actions différées de l'en-tête : relocalisation du dossier et
        // réparation des miniatures (jamais des MP3).
        let mut relocalize = false;
        let mut repair_thumbnails = false;
        // Au moins une piste a un lien source : la réparation des miniatures a un
        // sens (elle ne touche jamais aux fichiers audio).
        let has_sources = self.rows.iter().any(|row| row.source_url.is_some());
        // Le bouton « Marqueur » n'apparaît qu'une fois toute la playlist en
        // local. Il reste visible (grisé) pendant le marquage pour ne pas faire
        // sauter l'en-tête ; la barre de progression montre alors l'avancement.
        let markers_running = self.markers_running;
        let can_mark = !running && to_download == 0 && !self.rows.is_empty();
        // Tous les titres locaux portent déjà un hot cue : le bouton devient
        // « Recalculer » (relance possible pour corriger d'anciennes positions).
        let all_marked = to_download == 0 && total_rows > 0 && marked_count == total_rows;

        section_frame()
            .inner_margin(egui::Margin::same(16.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if styled_button(ui, tr("Retour"), GHOST_BUTTON, !running).clicked() {
                        back = true;
                    }
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(&name).size(14.0).strong().color(WHITE),
                        );
                        let subtitle = if loading {
                            tr("Chargement de la playlist…").to_string()
                        } else if to_download == 0 {
                            tr_fmt(
                                "{} titre(s), {} déjà marqué(s).",
                                &[&total, &marked_count],
                            )
                        } else {
                            tr_fmt(
                                "{} titre(s) au total, {} à télécharger.",
                                &[&total, &to_download],
                            )
                        };
                        ui.label(RichText::new(subtitle).size(11.0).color(MUTED));
                    });
                    if can_mark {
                        ui.add_space(12.0);
                        if markers_running {
                            ui.spinner();
                        }
                        let style = if markers_running || all_marked {
                            GHOST_BUTTON
                        } else {
                            PRIMARY_BUTTON
                        };
                        let label = if all_marked {
                            tr("Recalculer")
                        } else {
                            tr("Marqueur")
                        };
                        if styled_button(ui, label, style, !markers_running).clicked() {
                            markers = true;
                        }
                    }
                    if !loading && has_sources {
                        ui.add_space(8.0);
                        if styled_button(ui, tr("Réparer miniatures"), GHOST_BUTTON, !running)
                            .clicked()
                        {
                            repair_thumbnails = true;
                        }
                    }
                });
            });

        // Avertissement nuancé : le dossier mémorisé a bougé (déplacé, renommé
        // ou supprimé). La synchro auto est en pause par sécurité — aucun
        // re-téléchargement — et l'utilisateur peut relocaliser le dossier.
        if matches!(folder_state, FolderState::Missing | FolderState::Relocated) {
            let (title, detail, color) = if folder_state == FolderState::Relocated {
                (
                    tr("Dossier retrouvé sous un autre nom"),
                    tr("Le dossier mémorisé a été renommé ; son contenu a été réassocié par sa signature. Aucun fichier n'a été re-téléchargé."),
                    SKY,
                )
            } else {
                (
                    tr("Dossier introuvable"),
                    tr("Le dossier mémorisé est absent (déplacé ou supprimé). La synchronisation automatique est mise en pause par sécurité : aucun fichier n'est re-téléchargé. Relocalisez le dossier pour vérifier ce qui est déjà présent."),
                    AMBER,
                )
            };
            section_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(12.0).strong().color(color));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if styled_button(ui, tr("Relocaliser"), GHOST_BUTTON, !running).clicked() {
                            relocalize = true;
                        }
                    });
                });
                ui.add_space(4.0);
                ui.label(RichText::new(detail).size(11.0).color(MUTED));
            });
        }

        if back {
            self.close_sync_playlist();
            return;
        }
        if relocalize {
            self.relocalize_sync_playlist(ctx);
        }
        if repair_thumbnails {
            self.spawn_thumbnail_repair(ctx);
        }
        if markers {
            self.spawn_markers(ctx);
        }
        if loading {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    RichText::new(tr("Récupération des titres de la playlist…"))
                        .size(12.0)
                        .color(WHITE),
                );
            });
            return;
        }
        if self.rows.is_empty() {
            ui.add_space(10.0);
            ui.label(
                RichText::new(tr("Cette playlist ne contient aucun titre."))
                    .size(12.0)
                    .color(MUTED),
            );
            return;
        }

        self.progress(ui);
        self.track_table(ui, ctx);
    }

    /// Referme la vue détaillée et revient à la liste des playlists.
    fn close_sync_playlist(&mut self) {
        if self.running {
            return;
        }
        self.sync_open = None;
        self.rows.clear();
        self.started.clear();
        self.playlist = None;
        self.playlist_label.clear();
        self.total = 0;
        self.done = 0;
        self.summary = None;
        self.error = None;
        self.current_output_dir = None;
    }

    /// État du dossier d'une playlist d'après le registre et le nom courant.
    ///
    /// Le nom de dossier dérive du **nom** de la playlist : si l'utilisateur
    /// renomme le dossier, on retombe sur `root_path` mémorisé. Dossier mémorisé
    /// absent mais dossier dérivé présent → renommé (relocalisé) ; les deux
    /// absents → dossier introuvable (synchro en pause, « Relocaliser » proposé).
    fn folder_state_for(&self, playlist_id: &str, name: &str) -> FolderState {
        let derived = Path::new(&self.out_dir)
            .join(fs_organizer::playlist_directory_name(name, false));
        match self.ledger.entry(playlist_id) {
            Some(entry) if !entry.root_path.is_empty() => {
                if Path::new(&entry.root_path).is_dir() {
                    FolderState::Ok
                } else if derived.is_dir() {
                    FolderState::Relocated
                } else {
                    FolderState::Missing
                }
            }
            _ => {
                if derived.is_dir() {
                    FolderState::Ok
                } else {
                    FolderState::New
                }
            }
        }
    }

    /// Carte de configuration BYO API : identifiants, URI de redirection, guide.
    fn spotify_sync_config(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let running = self.running;
        let connected = self.spotify_sync.is_connected();
        let connecting = self.spotify_sync.connecting;
        let mut changed = false;

        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr("Connexion Spotify (BYO API)"))
                        .size(14.0)
                        .strong()
                        .color(WHITE),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (text, color) = if connected {
                        (tr("Connecté"), VIOLET)
                    } else {
                        (tr("Non connecté"), MUTED)
                    };
                    badge(ui, text, color);
                });
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(tr("Connectez votre propre application Spotify : lecture seule de vos playlists. Aucun téléchargement ne passe par l'API Spotify."))
                    .size(11.0)
                    .color(MUTED),
            );

            ui.add_space(10.0);
            ui.label(RichText::new(tr("Client ID")).size(11.0).color(MUTED));
            if ui
                .add_enabled(
                    !running,
                    egui::TextEdit::singleline(&mut self.spotify_sync.client_id)
                        .desired_width(ui.available_width())
                        .font(egui::TextStyle::Small),
                )
                .changed()
            {
                changed = true;
            }

            ui.add_space(8.0);
            ui.label(
                RichText::new(tr("Client Secret (facultatif)"))
                    .size(11.0)
                    .color(MUTED),
            );
            let reveal = self.spotify_sync.reveal_secret;
            if ui
                .add_enabled(
                    !running,
                    egui::TextEdit::singleline(&mut self.spotify_sync.client_secret)
                        .password(!reveal)
                        .desired_width(ui.available_width())
                        .font(egui::TextStyle::Small),
                )
                .changed()
            {
                changed = true;
            }
            if ui
                .add_enabled(
                    !running,
                    egui::Checkbox::new(&mut self.spotify_sync.reveal_secret, tr("Afficher")),
                )
                .changed()
            {
                changed = true;
            }

            ui.add_space(10.0);
            ui.label(
                RichText::new(tr(
                    "URI de redirection à déclarer dans le tableau de bord Spotify :",
                ))
                .size(11.0)
                .color(MUTED),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                egui::Frame::none()
                    .fill(BLACK.gamma_multiply(0.45))
                    .rounding(Rounding::same(6.0))
                    .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(spotify_oauth::REDIRECT_URI)
                                .size(11.0)
                                .monospace()
                                .color(VIOLET_TEXT),
                        );
                    });
                if styled_button(ui, tr("Copier"), GHOST_BUTTON, true).clicked() {
                    ctx.copy_text(spotify_oauth::REDIRECT_URI.to_string());
                    self.set_toast(ctx, tr("URI de redirection copiée."));
                }
            });

            ui.add_space(8.0);
            ui.collapsing(tr("Mini-guide"), |ui| {
                ui.label(
                    RichText::new(tr("Nom conseillé : TrackWee Sync"))
                        .size(11.0)
                        .color(MUTED),
                );
                ui.label(
                    RichText::new(tr(
                        "Description : Read-only utility to view and compare playlist tracks locally",
                    ))
                    .size(11.0)
                    .color(MUTED),
                );
                ui.label(
                    RichText::new(tr(
                        "Ajoutez l'URI de redirection ci-dessus dans votre application Spotify, puis autorisez l'accès.",
                    ))
                    .size(11.0)
                    .color(MUTED),
                );
            });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if connecting {
                    ui.spinner();
                    ui.label(
                        RichText::new(tr("Connexion en cours…"))
                            .size(12.0)
                            .color(WHITE),
                    );
                    if styled_button(ui, tr("Annuler"), GHOST_BUTTON, true).clicked() {
                        if let Some(token) = &self.spotify_sync.auth_cancel {
                            token.cancel();
                        }
                    }
                } else if connected {
                    if styled_button(ui, tr("Déconnecter"), danger_button(), !running).clicked() {
                        self.disconnect_spotify(ctx);
                    }
                } else {
                    let can_connect = !running && !self.spotify_sync.client_id.trim().is_empty();
                    if styled_button(ui, tr("Se connecter"), PRIMARY_BUTTON, can_connect).clicked() {
                        self.start_spotify_auth(ctx);
                    }
                }
            });

            if let Some(created_at) = self.spotify_sync.api_created_at {
                let days = days_until_api_expiry(created_at);
                let color = if days <= 0 {
                    RED
                } else if days <= SPOTIFY_APP_WARN_DAYS {
                    AMBER
                } else {
                    MUTED
                };
                let text = if days <= 0 {
                    tr("Application Spotify arrivée à expiration : recréez-la, puis reconnectez-vous.")
                        .to_string()
                } else {
                    tr_fmt(
                        "Validité de l'application Spotify : {} jour(s) restant(s) sur 180.",
                        &[&days],
                    )
                };
                ui.add_space(6.0);
                ui.label(RichText::new(text).size(11.0).color(color));
            }

            if let Some(error) = self.spotify_sync.auth_error.clone() {
                ui.add_space(6.0);
                ui.label(RichText::new(error).size(11.0).color(RED));
            }
        });

        if changed {
            self.save_settings();
        }
    }

    /// Tableau des playlists du compte : compteurs, diff local et bouton
    /// « Ouvrir » (aucune synchronisation ne démarre sans ouvrir une playlist).
    ///
    /// Les playlists dont la synchronisation d'arrière-plan est activée sont
    /// mises en évidence (ligne teintée « violet », pastille et bouton
    /// « Désactiver ») ; les autres affichent « Synchroniser ».
    fn spotify_sync_table(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let connected = self.spotify_sync.is_connected();
        let loading = self.spotify_sync.loading;
        let running = self.running;
        let mut refresh = false;
        // Ouvrir une playlist déclenche une tâche de fond : l'action est
        // différée pour ne pas emprunter `self` pendant l'itération.
        let mut open_playlist: Option<UserPlaylistInfo> = None;
        // Même principe pour « Synchroniser » : ouverture puis téléchargement
        // automatique des titres manquants.
        let mut sync_playlist: Option<UserPlaylistInfo> = None;
        // Désactivation d'une playlist déjà synchronisée (quitte le menu du tray).
        let mut deactivate_playlist: Option<UserPlaylistInfo> = None;

        // Ordre d'affichage : les playlists synchronisées en tête, puis par
        // nombre de titres décroissant (le plus grand en premier).
        let mut order: Vec<usize> = (0..self.spotify_sync.playlists.len()).collect();
        order.sort_by(|&a, &b| {
            let left = &self.spotify_sync.playlists[a];
            let right = &self.spotify_sync.playlists[b];
            let active_left = self.playlist_activated(&left.info.id);
            let active_right = self.playlist_activated(&right.info.id);
            active_right
                .cmp(&active_left)
                .then_with(|| right.info.track_count.cmp(&left.info.track_count))
        });

        // Indices de grille (en-tête compris) des playlists activées : sert au
        // teintage de la ligne par `with_row_color`.
        let activated_rows: HashSet<usize> = order
            .iter()
            .enumerate()
            .filter(|(_, &index)| {
                self.playlist_activated(&self.spotify_sync.playlists[index].info.id)
            })
            .map(|(position, _)| position + 1)
            .collect();

        section_frame()
            .inner_margin(egui::Margin::same(16.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr("Playlists du compte"))
                            .size(14.0)
                            .strong()
                            .color(WHITE),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if styled_button(
                            ui,
                            tr("Actualiser"),
                            GHOST_BUTTON,
                            connected && !loading && !running,
                        )
                        .clicked()
                        {
                            refresh = true;
                        }
                    });
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new(tr(
                        "Synchronisation en lecture seule — le dossier de chaque playlist est créé ou complété dans votre dossier de sortie.",
                    ))
                    .size(11.0)
                    .color(MUTED),
                );
                ui.label(
                    RichText::new(tr(
                        "Les playlists synchronisées en arrière-plan sont surlignées : « Désactiver » les retire du menu et de la synchro automatique.",
                    ))
                    .size(11.0)
                    .color(VIOLET_TEXT),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(tr(
                        "Règle de synchronisation : l'état local (nombre et noms de fichiers, complétés par une signature) est comparé à la playlist. Un fichier téléchargé hors du flux géré, ou non reconnu comme déjà présent, peut être re-téléchargé ; les fichiers locaux absents de la playlist restent « Local / Hors sync » et ne sont jamais supprimés automatiquement.",
                    ))
                    .size(11.0)
                    .color(MUTED),
                );
                ui.add_space(10.0);

                if !connected {
                    ui.label(RichText::new(tr("Non connecté")).size(12.0).color(MUTED));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(tr(
                            "Connectez votre compte Spotify depuis les Paramètres pour afficher vos playlists.",
                        ))
                        .size(11.0)
                        .color(MUTED),
                    );
                    ui.add_space(8.0);
                    if styled_button(ui, tr("Ouvrir les Paramètres"), PRIMARY_BUTTON, true).clicked()
                    {
                        self.settings_open = true;
                    }
                    return;
                }
                if loading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new(tr("Chargement des playlists…"))
                                .size(12.0)
                                .color(WHITE),
                        );
                    });
                    return;
                }
                if self.spotify_sync.playlists.is_empty() {
                    ui.label(
                        RichText::new(tr(
                            "Cliquez sur « Actualiser » pour charger vos playlists Spotify.",
                        ))
                        .size(12.0)
                        .color(MUTED),
                    );
                    return;
                }

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let row_colors = activated_rows.clone();
                        egui::Grid::new("sync_playlists")
                            .num_columns(6)
                            .min_col_width(24.0)
                            .spacing([8.0, 8.0])
                            .with_row_color(move |row, style| {
                                if row_colors.contains(&row) {
                                    // Teinte violette : la ligne activée se détache.
                                    Some(VIOLET.gamma_multiply(0.18))
                                } else if row % 2 == 1 {
                                    Some(style.visuals.faint_bg_color)
                                } else {
                                    None
                                }
                            })
                            .show(ui, |ui| {
                                header_label(ui, tr("PLAYLIST"));
                                header_label(ui, tr("PROPRIÉTAIRE"));
                                header_label(ui, tr("TITRES"));
                                header_label(ui, tr("EN LOCAL"));
                                header_label(ui, "");
                                header_label(ui, "");
                                ui.end_row();

                                for &index in &order {
                                    let row = &self.spotify_sync.playlists[index];
                                    let is_active = self.playlist_activated(&row.info.id);
                                    ui.vertical(|ui| {
                                        ui.add_sized(
                                            [220.0, 18.0],
                                            egui::Label::new(
                                                RichText::new(&row.info.name)
                                                    .color(if is_active { VIOLET_TEXT } else { WHITE })
                                                    .size(13.0),
                                            )
                                            .truncate(),
                                        );
                                        if is_active {
                                            ui.label(
                                                RichText::new(tr("● Synchronisation activée"))
                                                    .size(10.0)
                                                    .color(VIOLET_TEXT),
                                            );
                                        } else {
                                            let (status, color) = match row.folder_state {
                                                FolderState::Missing => {
                                                    (tr("Dossier introuvable"), AMBER)
                                                }
                                                FolderState::Relocated => {
                                                    (tr("Dossier renommé"), SKY)
                                                }
                                                _ if row.folder_exists => {
                                                    (tr("Dossier existant"), MUTED)
                                                }
                                                _ => (tr("Nouveau dossier"), VIOLET_TEXT),
                                            };
                                            ui.label(RichText::new(status).size(10.0).color(color));
                                        }
                                    });
                                    let owner = row.info.owner.clone().unwrap_or_else(|| "—".to_string());
                                    ui.add_sized(
                                        [120.0, 18.0],
                                        egui::Label::new(
                                            RichText::new(owner).size(12.0).color(MUTED),
                                        )
                                        .truncate(),
                                    );
                                    ui.label(
                                        RichText::new(row.info.track_count.to_string())
                                            .size(12.0)
                                            .color(MUTED),
                                    );
                                    ui.label(
                                        RichText::new(row.local_count.to_string())
                                            .size(12.0)
                                            .color(MUTED),
                                    );
                                    if styled_button(
                                        ui,
                                        tr("Ouvrir"),
                                        GHOST_BUTTON,
                                        !loading && !running,
                                    )
                                    .clicked()
                                    {
                                        open_playlist = Some(row.info.clone());
                                    }
                                    if is_active {
                                        if styled_button(
                                            ui,
                                            tr("Désactiver"),
                                            danger_button(),
                                            !loading && !running,
                                        )
                                        .clicked()
                                        {
                                            deactivate_playlist = Some(row.info.clone());
                                        }
                                    } else if styled_button(
                                        ui,
                                        tr("Synchroniser"),
                                        PRIMARY_BUTTON,
                                        !loading && !running,
                                    )
                                    .clicked()
                                    {
                                        sync_playlist = Some(row.info.clone());
                                    }
                                    ui.end_row();
                                }
                            });
                    });
            });

        if refresh {
            self.refresh_sync_playlists(ctx);
        }
        if let Some(info) = open_playlist {
            self.open_sync_playlist(ctx, info);
        }
        if let Some(info) = sync_playlist {
            self.sync_playlist_now(ctx, info);
        }
        if let Some(info) = deactivate_playlist {
            self.deactivate_sync_playlist(ctx, info);
        }
    }

    /// Démarre le flux OAuth PKCE : ouvre le navigateur puis attend le rappel
    /// local, sans jamais bloquer la boucle de rendu.
    fn start_spotify_auth(&mut self, ctx: &egui::Context) {
        if self.spotify_sync.connecting {
            return;
        }
        let client_id = self.spotify_sync.client_id.trim().to_string();
        if client_id.is_empty() {
            let message = tr("Renseignez un Client ID avant de vous connecter.").to_string();
            self.spotify_sync.auth_error = Some(message.clone());
            self.set_toast(ctx, message);
            return;
        }
        let client_secret = self.spotify_sync.client_secret.trim().to_string();
        let pkce = spotify_oauth::generate_pkce();
        let state = spotify_oauth::new_state();
        let url = spotify_oauth::authorize_url(&client_id, &pkce, &state);
        let cancel = CancellationToken::new();

        self.spotify_sync.auth_cancel = Some(cancel.clone());
        self.spotify_sync.connecting = true;
        self.spotify_sync.auth_error = None;
        // L'identifiant est conservé dès maintenant : il survit ainsi au
        // redémarrage même si l'autorisation est finalement refusée.
        self.save_settings();

        let sender = self.sender.clone();
        let ctx = ctx.clone();
        open_url(&url);
        self.runtime.spawn(async move {
            let outcome = async {
                let code =
                    spotify_oauth::await_redirect(&state, Duration::from_secs(300), &cancel).await?;
                let http = spotify_oauth::http_client()?;
                spotify_oauth::exchange_code(
                    &http,
                    &client_id,
                    Some(client_secret.as_str()),
                    &code,
                    &pkce.verifier,
                )
                .await
            }
            .await;

            let message = match outcome {
                Ok(set) => WorkerMessage::TokenReady {
                    access_token: set.access_token,
                    refresh_token: set.refresh_token,
                    expires_at: set.expires_at,
                },
                // Chaîne vide : annulation par l'utilisateur (aucune erreur à afficher).
                Err(_) if cancel.is_cancelled() => WorkerMessage::AuthFailed(String::new()),
                Err(error) => WorkerMessage::AuthFailed(describe_error(&error)),
            };
            let _ = sender.send(message);
            ctx.request_repaint();
        });
    }

    /// Oublie les jetons locaux (aucune révocation côté serveur).
    fn disconnect_spotify(&mut self, ctx: &egui::Context) {
        self.spotify_sync.access_token = None;
        self.spotify_sync.refresh_token = None;
        self.spotify_sync.token_expires_at = 0;
        self.spotify_sync.playlists.clear();
        self.spotify_sync.auth_error = None;
        // Une reconnexion éventuelle rechargera la liste du compte.
        self.sync_auto_loaded = false;
        self.save_settings();
        self.set_toast(
            ctx,
            tr("Déconnecté : les jetons locaux ont été supprimés."),
        );
    }

    /// Charge les playlists du compte à la **première** ouverture de l'onglet
    /// « Spotify Sync » : la liste s'affiche directement, sans clic sur
    /// « Actualiser ». Une seule tentative par session (le bouton « Actualiser »
    /// reste disponible pour forcer une mise à jour).
    fn maybe_autoload_sync_playlists(&mut self, ctx: &egui::Context) {
        if self.sync_auto_loaded || !self.spotify_sync.is_connected() {
            return;
        }
        self.sync_auto_loaded = true;
        if self.spotify_sync.playlists.is_empty()
            && !self.spotify_sync.loading
            && !self.running
        {
            self.refresh_sync_playlists(ctx);
        }
    }

    /// Récupère les playlists du compte (métadonnées seules) en tâche de fond.
    fn refresh_sync_playlists(&mut self, ctx: &egui::Context) {
        if self.spotify_sync.loading || self.running || !self.spotify_sync.is_connected() {
            return;
        }
        self.spotify_sync.loading = true;
        self.spotify_sync.auth_error = None;

        let creds = self.spotify_sync.credentials();
        let config = self.build_config();
        let root = config.out_dir.clone();
        let ascii = config.ascii_filenames;
        let extension = config.format.extension().unwrap_or("mp3").to_string();
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let message = run_sync_playlists(creds, root, ascii, extension, sender.clone()).await;
            let _ = sender.send(message);
            ctx.request_repaint();
        });
    }

    /// Ouvre une playlist : récupère ses titres et calcule le diff local en
    /// tâche de fond, puis bascule sur la vue détaillée (aucune synchro
    /// automatique — c'est le bouton « Télécharger » qui agit).
    fn open_sync_playlist(&mut self, ctx: &egui::Context, info: UserPlaylistInfo) {
        if self.running || self.sync_open.is_some() {
            return;
        }
        if !self.spotify_sync.is_connected() {
            let message = tr("Non connecté").to_string();
            self.error = Some(message.clone());
            self.set_toast(ctx, message);
            return;
        }

        self.error = None;
        self.rows.clear();
        self.started.clear();
        self.playlist = None;
        self.playlist_label.clear();
        self.total = 0;
        self.done = 0;
        self.summary = None;
        self.current_output_dir = None;
        self.sync_open = Some(SyncOpen {
            id: info.id.clone(),
            name: info.name.clone(),
            total: info.track_count as usize,
            loading: true,
            folder_state: FolderState::Ok,
        });

        // Entrée de registre existante : fournit `root_path` (dossier renommé)
        // et la signature attendue (dossier déplacé) pour éviter de tout
        // re-télécharger.
        let creds = self.spotify_sync.credentials();
        let config = self.build_config();
        let existing = self.ledger.entry(&info.id).cloned();
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let message = run_open_playlist(info, creds, config, existing, sender.clone()).await;
            let _ = sender.send(message);
            ctx.request_repaint();
        });
    }

    /// Relocalise le dossier d'une playlist dont le chemin mémorisé est
    /// introuvable : l'utilisateur désigne le dossier, qui devient le
    /// `root_path` du registre, puis la playlist est ré-ouverte — le scan local
    /// repère aussitôt ce qui est déjà présent (aucun re-téléchargement).
    fn relocalize_sync_playlist(&mut self, ctx: &egui::Context) {
        let Some(open) = self.sync_open.as_ref() else {
            return;
        };
        let id = open.id.clone();
        let name = open.name.clone();
        let total = open.total as u32;
        let Some(dir) = rfd::FileDialog::new()
            .set_directory(&self.out_dir)
            .pick_folder()
        else {
            return;
        };
        let mut entry = self.ledger.entry(&id).cloned().unwrap_or_default();
        entry.playlist_id = id.clone();
        entry.name = name.clone();
        entry.root_path = dir.to_string_lossy().to_string();
        self.ledger.upsert(entry);
        self.ledger.save();
        let info = UserPlaylistInfo {
            id,
            name,
            owner: None,
            track_count: total,
            collaborative: false,
        };
        self.sync_open = None;
        self.open_sync_playlist(ctx, info);
    }

    /// Synchronise une playlist d'un seul geste : l'ouvre puis télécharge
    /// aussitôt les titres manquants, avec le moteur habituel (bouton
    /// « Synchroniser » du tableau et roue du menu de la zone de notification).
    fn sync_playlist_now(&mut self, ctx: &egui::Context, info: UserPlaylistInfo) {
        if self.running {
            return;
        }
        // Synchroniser une playlist l'active pour l'arrière-plan : elle rejoint
        // le menu de la zone de notification et la synchronisation périodique.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.tray_activated.insert(info.id.clone());
            self.save_settings();
        }
        // L'utilisateur reste sur « Spotify Sync » et retombe sur la vue
        // détaillée de la playlist en cours de synchronisation.
        self.source = SourceKind::SpotifySync;
        self.settings_open = false;
        self.sync_open = None;
        self.sync_autostart = true;
        self.open_sync_playlist(ctx, info);
    }

    /// La synchronisation d'arrière-plan de cette playlist est-elle activée ?
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn playlist_activated(&self, id: &str) -> bool {
        self.tray_activated.contains(id)
    }

    /// Hors macOS/Windows, la zone de notification n'existe pas : aucune playlist
    /// n'est jamais activée.
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    fn playlist_activated(&self, _id: &str) -> bool {
        false
    }

    /// Désactive la synchronisation d'arrière-plan d'une playlist : elle quitte
    /// le menu de la zone de notification et la synchro automatique (ses
    /// fichiers déjà téléchargés restent en place).
    fn deactivate_sync_playlist(&mut self, ctx: &egui::Context, info: UserPlaylistInfo) {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.tray_activated.remove(&info.id);
            self.auto_sync.retain(|target| {
                !matches!(target, SyncTarget::Spotify(queued) if queued.id == info.id)
            });
            self.save_settings();
        }
        self.set_toast(
            ctx,
            tr_fmt(
                "« {} » : synchronisation d'arrière-plan désactivée.",
                &[&info.name],
            ),
        );
    }

    // ----- Onglet « YouTube Sync » ----------------------------------------

    /// Vérifie les playlists YouTube sauvegardées à la **première** ouverture
    /// de l'onglet : la liste s'affiche sans passer par « Vérifier ». Une seule
    /// tentative par session (le bouton reste disponible pour forcer).
    fn maybe_autoload_youtube_playlists(&mut self, ctx: &egui::Context) {
        if self.yt_auto_loaded || self.youtube_sync.playlists.is_empty() {
            return;
        }
        self.yt_auto_loaded = true;
        if !self.youtube_sync.loading && !self.running {
            self.refresh_youtube_playlists(ctx);
        }
    }

    /// Résout chaque lien sauvegardé via yt-dlp : nom de la playlist, nombre de
    /// titres et diff local. C'est la « vérification » qui repère les nouveautés.
    fn refresh_youtube_playlists(&mut self, ctx: &egui::Context) {
        if self.youtube_sync.loading || self.running {
            return;
        }
        let entries: Vec<(String, String)> = self
            .youtube_sync
            .playlists
            .iter()
            .map(|row| (row.id.clone(), row.url.clone()))
            .collect();
        if entries.is_empty() {
            return;
        }
        self.youtube_sync.loading = true;
        self.youtube_sync.error = None;
        for row in &mut self.youtube_sync.playlists {
            row.checking = true;
            row.error = None;
        }

        let config = self.build_config();
        let root = config.out_dir.clone();
        let ascii = config.ascii_filenames;
        let extension = config.format.extension().unwrap_or("mp3").to_string();
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let message = run_youtube_playlists(entries, root, ascii, extension).await;
            let _ = sender.send(message);
            ctx.request_repaint();
        });
    }

    /// Ajoute une playlist YouTube à partir du lien saisi : l'identifiant est
    /// extrait et sauvegardé, puis la playlist est aussitôt vérifiée (nom,
    /// titres, diff local). Un lien déjà enregistré est simplement revérifié.
    fn add_youtube_playlist(&mut self, ctx: &egui::Context) {
        let url = self.youtube_sync.new_url.trim().to_string();
        if url.is_empty() {
            return;
        }
        let id = match trackwee::youtube::extract_playlist_id(&url) {
            Ok(id) => id,
            Err(_) => {
                let message = tr("Lien de playlist YouTube invalide.").to_string();
                self.youtube_sync.error = Some(message.clone());
                self.set_toast(ctx, message);
                return;
            }
        };
        if self.youtube_sync.playlists.iter().any(|row| row.id == id) {
            self.youtube_sync.new_url.clear();
            self.set_toast(ctx, tr("Cette playlist est déjà enregistrée."));
            self.refresh_youtube_playlists(ctx);
            return;
        }
        self.youtube_sync.playlists.push(YoutubeSyncRow {
            id: id.clone(),
            url,
            name: id,
            total: 0,
            local_count: 0,
            folder_exists: false,
            folder_state: FolderState::New,
            activated: false,
            checking: true,
            error: None,
        });
        self.youtube_sync.new_url.clear();
        self.save_settings();
        self.refresh_youtube_playlists(ctx);
    }

    /// Retire une playlist sauvegardée de la liste (le dossier et ses fichiers
    /// restent en place : jamais de suppression automatique).
    fn remove_youtube_playlist(&mut self, ctx: &egui::Context, id: &str, name: &str) {
        self.youtube_sync.playlists.retain(|row| row.id != id);
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.auto_sync.retain(|target| {
                !matches!(target, SyncTarget::YouTube { id: other, .. } if other == id)
            });
        }
        self.save_settings();
        self.set_toast(
            ctx,
            tr_fmt(
                "« {} » retirée de la liste — le dossier local et ses fichiers restent en place.",
                &[&name],
            ),
        );
    }

    /// Ouvre une playlist YouTube sauvegardée : résout ses titres via yt-dlp et
    /// calcule le diff local, puis bascule sur la vue détaillée. Aucun
    /// téléchargement automatique — c'est le bouton « Télécharger » qui agit
    /// (ou « Synchroniser », qui enchaîne).
    fn open_youtube_playlist(&mut self, ctx: &egui::Context, id: &str) {
        if self.running || self.sync_open.is_some() {
            return;
        }
        let Some(row) = self.youtube_sync.playlists.iter().find(|row| row.id == id) else {
            return;
        };
        let url = row.url.clone();
        let name = row.name.clone();
        let total = row.total;
        let id = row.id.clone();

        self.error = None;
        self.rows.clear();
        self.started.clear();
        self.playlist = None;
        self.playlist_label.clear();
        self.total = 0;
        self.done = 0;
        self.summary = None;
        self.current_output_dir = None;
        self.sync_open = Some(SyncOpen {
            id: id.clone(),
            name: name.clone(),
            total,
            loading: true,
            folder_state: FolderState::Ok,
        });

        // Entrée de registre existante : fournit `root_path` (dossier renommé)
        // et la signature attendue (dossier déplacé) pour éviter de tout
        // re-télécharger.
        let config = self.build_config();
        let existing = self.ledger.entry(&id).cloned();
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let message = run_open_youtube_playlist(id, url, config, existing).await;
            let _ = sender.send(message);
            ctx.request_repaint();
        });
    }

    /// Synchronise une playlist YouTube d'un seul geste : l'active pour
    /// l'arrière-plan, l'ouvre puis télécharge aussitôt les titres manquants.
    fn sync_youtube_playlist_now(&mut self, ctx: &egui::Context, id: &str) {
        if self.running {
            return;
        }
        if let Some(row) = self.youtube_sync.playlists.iter_mut().find(|row| row.id == id) {
            row.activated = true;
        }
        self.save_settings();
        self.source = SourceKind::YoutubeSync;
        self.settings_open = false;
        self.sync_open = None;
        self.sync_autostart = true;
        self.open_youtube_playlist(ctx, id);
    }

    /// Désactive la synchronisation d'arrière-plan d'une playlist YouTube :
    /// elle quitte le menu de la zone de notification et la synchro
    /// automatique (ses fichiers déjà téléchargés restent en place).
    fn deactivate_youtube_playlist(&mut self, ctx: &egui::Context, id: &str, name: &str) {
        if let Some(row) = self.youtube_sync.playlists.iter_mut().find(|row| row.id == id) {
            row.activated = false;
        }
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            self.auto_sync.retain(|target| {
                !matches!(target, SyncTarget::YouTube { id: other, .. } if other == id)
            });
        }
        self.save_settings();
        self.set_toast(
            ctx,
            tr_fmt(
                "« {} » : synchronisation d'arrière-plan désactivée.",
                &[&name],
            ),
        );
    }

    /// Écran « liste des playlists YouTube » : champ d'ajout par lien, tableau
    /// des playlists sauvegardées (vérification, ouverture, synchronisation).
    /// Mêmes garde-fous que Spotify Sync (dossier lié au registre, diff local,
    /// aucune suppression automatique).
    fn youtube_sync_table(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let loading = self.youtube_sync.loading;
        let running = self.running;
        let mut verify = false;
        let mut add = false;
        // Actions différées : évite d'emprunter `self` pendant l'itération.
        let mut open_playlist: Option<String> = None;
        let mut sync_playlist: Option<String> = None;
        let mut deactivate_playlist: Option<(String, String)> = None;
        let mut remove_playlist: Option<(String, String)> = None;

        // Ordre d'affichage : playlists activées en tête, puis par nombre de
        // titres décroissant.
        let mut order: Vec<usize> = (0..self.youtube_sync.playlists.len()).collect();
        order.sort_by(|&a, &b| {
            let left = &self.youtube_sync.playlists[a];
            let right = &self.youtube_sync.playlists[b];
            right
                .activated
                .cmp(&left.activated)
                .then_with(|| right.total.cmp(&left.total))
        });
        let activated_rows: HashSet<usize> = order
            .iter()
            .enumerate()
            .filter(|(_, &index)| self.youtube_sync.playlists[index].activated)
            .map(|(position, _)| position + 1)
            .collect();

        section_frame()
            .inner_margin(egui::Margin::same(16.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr("Playlists YouTube sauvegardées"))
                            .size(14.0)
                            .strong()
                            .color(WHITE),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if styled_button(
                            ui,
                            tr("Vérifier"),
                            GHOST_BUTTON,
                            !loading && !running && !self.youtube_sync.playlists.is_empty(),
                        )
                        .clicked()
                        {
                            verify = true;
                        }
                    });
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new(tr(
                        "Chaque playlist est retenue par son lien : TrackWee la vérifie et associe son dossier local. Ajoutez un lien, ouvrez la playlist, puis activez la synchronisation pour récupérer les nouveautés.",
                    ))
                    .size(11.0)
                    .color(MUTED),
                );
                ui.label(
                    RichText::new(tr(
                        "Les playlists synchronisées en arrière-plan sont surlignées : « Désactiver » les retire du menu et de la synchro automatique.",
                    ))
                    .size(11.0)
                    .color(VIOLET_TEXT),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(tr(
                        "Règle de synchronisation : l'état local (nombre et noms de fichiers, complétés par une signature) est comparé à la playlist. Un fichier téléchargé hors du flux géré, ou non reconnu comme déjà présent, peut être re-téléchargé ; les fichiers locaux absents de la playlist restent « Local / Hors sync » et ne sont jamais supprimés automatiquement.",
                    ))
                    .size(11.0)
                    .color(MUTED),
                );

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_enabled(
                        !running,
                        egui::TextEdit::singleline(&mut self.youtube_sync.new_url)
                            .hint_text("https://www.youtube.com/playlist?list=…")
                            .desired_width(ui.available_width() - 96.0)
                            .font(egui::TextStyle::Small),
                    );
                    if styled_button(ui, tr("Ajouter"), PRIMARY_BUTTON, !running).clicked() {
                        add = true;
                    }
                });

                if let Some(error) = self.youtube_sync.error.clone() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(error).size(11.0).color(RED));
                }

                ui.add_space(10.0);
                if self.youtube_sync.playlists.is_empty() {
                    ui.label(
                        RichText::new(tr(
                            "Aucune playlist enregistrée : collez un lien ci-dessus pour commencer.",
                        ))
                        .size(12.0)
                        .color(MUTED),
                    );
                    return;
                }

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let row_colors = activated_rows.clone();
                        egui::Grid::new("youtube_sync_playlists")
                            .num_columns(6)
                            .min_col_width(24.0)
                            .spacing([8.0, 8.0])
                            .with_row_color(move |row, style| {
                                if row_colors.contains(&row) {
                                    Some(VIOLET.gamma_multiply(0.18))
                                } else if row % 2 == 1 {
                                    Some(style.visuals.faint_bg_color)
                                } else {
                                    None
                                }
                            })
                            .show(ui, |ui| {
                                header_label(ui, tr("PLAYLIST"));
                                header_label(ui, tr("TITRES"));
                                header_label(ui, tr("EN LOCAL"));
                                header_label(ui, "");
                                header_label(ui, "");
                                header_label(ui, "");
                                ui.end_row();

                                for &index in &order {
                                    let row = &self.youtube_sync.playlists[index];
                                    let is_active = row.activated;
                                    ui.vertical(|ui| {
                                        ui.add_sized(
                                            [220.0, 18.0],
                                            egui::Label::new(
                                                RichText::new(&row.name)
                                                    .color(if is_active { VIOLET_TEXT } else { WHITE })
                                                    .size(13.0),
                                            )
                                            .truncate(),
                                        );
                                        if is_active {
                                            ui.label(
                                                RichText::new(tr("● Synchronisation activée"))
                                                    .size(10.0)
                                                    .color(VIOLET_TEXT),
                                            );
                                        } else if row.checking {
                                            ui.label(
                                                RichText::new(tr("Vérification…"))
                                                    .size(10.0)
                                                    .color(MUTED),
                                            );
                                        } else if let Some(error) = &row.error {
                                            ui.add_sized(
                                                [220.0, 14.0],
                                                egui::Label::new(
                                                    RichText::new(error).size(10.0).color(AMBER),
                                                )
                                                .truncate(),
                                            );
                                        } else {
                                            let (status, color) = match row.folder_state {
                                                FolderState::Missing => {
                                                    (tr("Dossier introuvable"), AMBER)
                                                }
                                                FolderState::Relocated => {
                                                    (tr("Dossier renommé"), SKY)
                                                }
                                                _ if row.folder_exists => {
                                                    (tr("Dossier existant"), MUTED)
                                                }
                                                _ => (tr("Nouveau dossier"), VIOLET_TEXT),
                                            };
                                            ui.label(RichText::new(status).size(10.0).color(color));
                                        }
                                    });
                                    ui.label(
                                        RichText::new(row.total.to_string())
                                            .size(12.0)
                                            .color(MUTED),
                                    );
                                    ui.label(
                                        RichText::new(row.local_count.to_string())
                                            .size(12.0)
                                            .color(MUTED),
                                    );
                                    if styled_button(
                                        ui,
                                        tr("Ouvrir"),
                                        GHOST_BUTTON,
                                        !loading && !running,
                                    )
                                    .clicked()
                                    {
                                        open_playlist = Some(row.id.clone());
                                    }
                                    if is_active {
                                        if styled_button(
                                            ui,
                                            tr("Désactiver"),
                                            danger_button(),
                                            !loading && !running,
                                        )
                                        .clicked()
                                        {
                                            deactivate_playlist =
                                                Some((row.id.clone(), row.name.clone()));
                                        }
                                    } else if styled_button(
                                        ui,
                                        tr("Synchroniser"),
                                        PRIMARY_BUTTON,
                                        !loading && !running,
                                    )
                                    .clicked()
                                    {
                                        sync_playlist = Some(row.id.clone());
                                    }
                                    if styled_button(ui, tr("Retirer"), GHOST_BUTTON, !loading && !running)
                                        .clicked()
                                    {
                                        remove_playlist = Some((row.id.clone(), row.name.clone()));
                                    }
                                    ui.end_row();
                                }
                            });
                    });
            });

        if verify {
            self.refresh_youtube_playlists(ctx);
        }
        if add {
            self.add_youtube_playlist(ctx);
        }
        if let Some(id) = open_playlist {
            self.open_youtube_playlist(ctx, &id);
        }
        if let Some(id) = sync_playlist {
            self.sync_youtube_playlist_now(ctx, &id);
        }
        if let Some((id, name)) = deactivate_playlist {
            self.deactivate_youtube_playlist(ctx, &id, &name);
        }
        if let Some((id, name)) = remove_playlist {
            self.remove_youtube_playlist(ctx, &id, &name);
        }
    }

    // ----- Zone de notification ------------------------------------------

    /// Dépile les actions du menu du tray et intercepte la fermeture de la
    /// fenêtre pour laisser l'application travailler en arrière-plan.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn handle_tray(&mut self, ctx: &egui::Context) {
        let Some(tray) = &self.tray else {
            return;
        };

        let mut commands = Vec::new();
        while let Some(command) = tray.poll() {
            commands.push(command);
        }
        for command in commands {
            match command {
                crate::tray::TrayCommand::Show => {
                    self.show_window(ctx);
                    self.source = SourceKind::SpotifySync;
                    self.settings_open = false;
                }
                crate::tray::TrayCommand::Quit => {
                    self.tray_quit = true;
                    // Retire l'icône tant que la boucle de messages est encore
                    // active : sur Windows, une icône laissée en place resterait
                    // visible après l'arrêt (icône « fantôme »).
                    self.remove_tray_icon();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                crate::tray::TrayCommand::OpenPlaylist(id) => {
                    self.show_window(ctx);
                    self.settings_open = false;
                    if let Some(info) = self.playlist_info(&id) {
                        self.source = SourceKind::SpotifySync;
                        self.open_sync_playlist(ctx, info);
                    } else if self.youtube_sync.playlists.iter().any(|row| row.id == id) {
                        self.source = SourceKind::YoutubeSync;
                        self.open_youtube_playlist(ctx, &id);
                    }
                }
                crate::tray::TrayCommand::SyncPlaylist(id) => {
                    self.show_window(ctx);
                    if let Some(info) = self.playlist_info(&id) {
                        self.sync_playlist_now(ctx, info);
                    } else if self.youtube_sync.playlists.iter().any(|row| row.id == id) {
                        self.sync_youtube_playlist_now(ctx, &id);
                    }
                }
                crate::tray::TrayCommand::SyncAll => {
                    self.show_window(ctx);
                    self.start_auto_sync(ctx);
                }
                crate::tray::TrayCommand::Refresh => {
                    self.refresh_sync_playlists(ctx);
                    self.refresh_youtube_playlists(ctx);
                }
                crate::tray::TrayCommand::ViewRelease => {
                    open_url(GITHUB_URL);
                }
            }
        }

        // Fermeture de la fenêtre = passage en arrière-plan, sauf si l'arrêt a
        // été demandé explicitement depuis le menu du tray.
        if !self.tray_quit && ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.show_window(ctx);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.set_toast(
                ctx,
                tr("TrackWee continue la synchronisation en arrière-plan."),
            );
        }

        // Le menu reflète l'état courant : compteurs et synchro en cours.
        self.refresh_tray_menu();

        // Reprend la file si une synchronisation manuelle a repoussé la suite.
        if !self.auto_sync.is_empty() && !self.auto_sync_busy && !self.running {
            self.advance_auto_sync(ctx);
        }
    }

    /// Réaffiche et met au premier plan la fenêtre principale.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn show_window(&self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// Retire définitivement l'icône de la zone de notification.
    ///
    /// L'icône est retirée immédiatement (et non à la destruction de `App`) pour
    /// qu'elle disparaisse même si le programme met du temps à se terminer.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn remove_tray_icon(&mut self) {
        if let Some(mut tray) = self.tray.take() {
            tray.remove();
        }
    }

    /// Retrouve les métadonnées d'une playlist à partir de son identifiant.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn playlist_info(&self, id: &str) -> Option<UserPlaylistInfo> {
        self.spotify_sync
            .playlists
            .iter()
            .find(|row| row.info.id == id)
            .map(|row| row.info.clone())
    }

    /// Reconstruit le menu du tray lorsque les compteurs ou l'état changent.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn refresh_tray_menu(&mut self) {
        let Some(tray) = &self.tray else {
            return;
        };
        let playlists: Vec<crate::tray::TrayPlaylist> = self
            .spotify_sync
            .playlists
            .iter()
            .filter(|row| self.tray_activated.contains(&row.info.id))
            .map(|row| crate::tray::TrayPlaylist {
                id: row.info.id.clone(),
                name: row.info.name.clone(),
                local: row.local_count,
                total: row.info.track_count as usize,
            })
            .chain(
                self.youtube_sync
                    .playlists
                    .iter()
                    .filter(|row| row.activated)
                    .map(|row| crate::tray::TrayPlaylist {
                        id: row.id.clone(),
                        name: row.name.clone(),
                        local: row.local_count,
                        total: row.total,
                    }),
            )
            .collect();
        let syncing = self.running || self.auto_sync_busy;
        // Indicateur « Voir la release » : seule une version plus récente non
        // ignorée est affichée ; l'icône du tray, elle, n'est jamais modifiée.
        let release = self
            .latest_release
            .as_deref()
            .filter(|version| self.release_dismissed.as_deref() != Some(*version));
        let signature = {
            let mut value = String::new();
            for playlist in &playlists {
                value.push_str(&format!(
                    "{}:{}/{}/{};",
                    playlist.name, playlist.local, playlist.total, playlist.id
                ));
            }
            value.push_str(if syncing { "sync" } else { "idle" });
            value.push_str(release.unwrap_or(""));
            value
        };
        if self.tray_signature.as_deref() == Some(signature.as_str()) {
            return;
        }
        tray.update_menu(&playlists, syncing, release);
        self.tray_signature = Some(signature);
    }

    /// Met les playlists **activées** (Spotify et YouTube) en file de
    /// synchronisation (toutes les 6 heures, ou à la demande depuis le menu du
    /// tray).
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn start_auto_sync(&mut self, ctx: &egui::Context) {
        let mut targets: std::collections::VecDeque<SyncTarget> = std::collections::VecDeque::new();
        if self.spotify_sync.is_connected() {
            for row in &self.spotify_sync.playlists {
                if self.tray_activated.contains(&row.info.id) {
                    targets.push_back(SyncTarget::Spotify(row.info.clone()));
                }
            }
        }
        for row in &self.youtube_sync.playlists {
            if row.activated {
                targets.push_back(SyncTarget::YouTube {
                    id: row.id.clone(),
                    url: row.url.clone(),
                    name: row.name.clone(),
                });
            }
        }
        self.auto_sync = targets;
        if self.auto_sync.is_empty() {
            return;
        }
        self.advance_auto_sync(ctx);
    }

    /// Lance la synchronisation suivante de la file, une playlist à la fois.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    fn advance_auto_sync(&mut self, ctx: &egui::Context) {
        if self.auto_sync_busy || self.running {
            return;
        }
        let Some(target) = self.auto_sync.pop_front() else {
            return;
        };
        self.auto_sync_busy = true;

        let config = self.build_config();
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        match target {
            SyncTarget::Spotify(info) => {
                let creds = self.spotify_sync.credentials();
                // Entrée de registre : fournit le dossier réel (`root_path`). Un
                // dossier mémorisé introuvable met la passe en pause (aucun
                // re-téléchargement).
                let existing = self.ledger.entry(&info.id).cloned();
                self.runtime.spawn(async move {
                    let message =
                        run_auto_sync(info, creds, config, existing, sender.clone()).await;
                    let _ = sender.send(message);
                    ctx.request_repaint();
                });
            }
            SyncTarget::YouTube { id, url, name } => {
                let existing = self.ledger.entry(&id).cloned();
                self.runtime.spawn(async move {
                    let message =
                        run_auto_sync_youtube(id, name, url, config, existing).await;
                    let _ = sender.send(message);
                    ctx.request_repaint();
                });
            }
        }
    }

    fn exportify_step(&mut self, ui: &mut egui::Ui) {
        section_frame()
            .inner_margin(egui::Margin::same(16.0))
            .show(ui, |ui| {
                // Même hauteur que le bloc « TrackWee » de la barre latérale :
                // les deux colonnes démarrent au même niveau, leurs bords
                // inférieurs s'alignent donc aussi. La marge interne (16 px de
                // chaque côté) est retirée de la hauteur totale mesurée.
                ui.set_min_height((self.brand_height - 32.0).max(0.0));
                let running = self.running;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(tr("Source de la playlist"))
                                .size(14.0)
                                .strong()
                                .color(WHITE),
                        );
                        let hint = match self.source {
                            SourceKind::Spotify => tr(
                                "1. Connectez-vous sur Exportify  •  2. Exportez la playlist  •  3. Déposez le CSV ici",
                            ),
                            SourceKind::Youtube => {
                                tr("Collez le lien d'une playlist YouTube pour commencer.")
                            }
                            SourceKind::SpotifySync => tr(
                                "Connectez votre propre application Spotify : lecture seule de vos playlists. Aucun téléchargement ne passe par l'API Spotify.",
                            ),
                            SourceKind::YoutubeSync => tr(
                                "Playlists YouTube sauvegardées par leur lien : ajoutez un lien, vérifiez, ouvrez puis activez la synchronisation d'arrière-plan.",
                            ),
                        };
                        ui.label(RichText::new(hint).size(12.0).color(MUTED));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Deux boutons principaux seulement : Spotify et YouTube
                        // mènent à la synchronisation manuelle (zone actuelle).
                        // L'accès à la synchronisation d'arrière-plan se trouve
                        // sous cette section (voir `sync_entry`).
                        for kind in [SourceKind::Youtube, SourceKind::Spotify] {
                            let active = match kind {
                                SourceKind::Spotify => matches!(
                                    self.source,
                                    SourceKind::Spotify | SourceKind::SpotifySync
                                ),
                                _ => matches!(
                                    self.source,
                                    SourceKind::Youtube | SourceKind::YoutubeSync
                                ),
                            };
                            let label = source_label(kind);
                            let style = if active { PRIMARY_BUTTON } else { GHOST_BUTTON };
                            if styled_button(ui, label, style, !running).clicked()
                                && self.source != kind
                            {
                                // Changer de plateforme repart d'une ardoise
                                // vierge : la playlist chargée (CSV/démo) ne doit
                                // pas l'emporter sur la nouvelle source choisie.
                                self.clear();
                                self.sync_open = None;
                                self.source = kind;
                            }
                        }
                    });
                });
                // Les onglets de synchronisation n'utilisent pas d'URL : la
                // rangée de saisie reste réservée aux sources publiques
                // (Spotify/YouTube).
                if matches!(self.source, SourceKind::SpotifySync | SourceKind::YoutubeSync) {
                    return;
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (open_label, open_target) = match self.source {
                            SourceKind::Spotify => ("Exportify", "https://exportify.net/"),
                            SourceKind::Youtube => ("YouTube", "https://www.youtube.com/"),
                            SourceKind::SpotifySync => ("Spotify", "https://developer.spotify.com/dashboard"),
                            SourceKind::YoutubeSync => ("YouTube", "https://www.youtube.com/"),
                        };
                        if styled_button(ui, &tr_fmt("Ouvrir {}", &[&open_label]), GHOST_BUTTON, true)
                            .clicked()
                        {
                            open_url(open_target);
                        }
                        let hint = match self.source {
                            SourceKind::Spotify => "https://open.spotify.com/playlist/…",
                            SourceKind::Youtube => "https://www.youtube.com/playlist?list=…",
                            SourceKind::SpotifySync | SourceKind::YoutubeSync => "",
                        };
                        ui.add_enabled(
                            !running,
                            egui::TextEdit::singleline(&mut self.url)
                                .hint_text(hint)
                                .desired_width(ui.available_width())
                                .font(egui::TextStyle::Small),
                        );
                    });
                });
            });
    }

    /// Accès à la synchronisation d'arrière-plan de la plateforme courante,
    /// placé **sous** la section « Source de la playlist ». Les deux boutons
    /// principaux (Spotify, YouTube) restent donc dédiés à la synchronisation
    /// manuelle ; cet accès ouvre l'écran de synchronisation dédié (et sert de
    /// retour vers la sync manuelle).
    fn sync_entry(&mut self, ui: &mut egui::Ui) {
        let running = self.running;
        let in_sync = matches!(self.source, SourceKind::SpotifySync | SourceKind::YoutubeSync);
        let (title, target) = if in_sync {
            let (title, platform) = match self.source {
                SourceKind::YoutubeSync => (tr("Synchronisation YouTube"), SourceKind::Youtube),
                _ => (tr("Synchronisation Spotify"), SourceKind::Spotify),
            };
            (title, platform)
        } else {
            match self.source {
                SourceKind::Youtube => (tr("Synchronisation YouTube"), SourceKind::YoutubeSync),
                _ => (tr("Synchronisation Spotify"), SourceKind::SpotifySync),
            }
        };
        let mut go = false;
        section_frame()
            .inner_margin(egui::Margin::same(16.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(14.0).strong().color(WHITE));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if in_sync {
                            format!("← {}", tr("Retour"))
                        } else {
                            tr("Ouvrir la synchronisation").to_string()
                        };
                        if styled_button(ui, &label, GHOST_BUTTON, !running).clicked() {
                            go = true;
                        }
                    });
                });
            });
        if go {
            self.clear();
            self.sync_open = None;
            self.source = target;
        }
    }

    /// Boutons de chargement, placés juste au-dessus de la zone de dépôt.
    fn csv_actions(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            // Léger retrait pour que le bouton tombe exactement sur l'axe des
            // autres éléments de la colonne.
            ui.add_space(3.0);
            // Le parcours de CSV Exportify ne concerne que la source Spotify.
            if self.source == SourceKind::Spotify
                && styled_button(ui, tr("Parcourir un CSV"), LIGHT_BUTTON, !self.running).clicked()
            {
                if let Some(file) = rfd::FileDialog::new()
                    .add_filter("CSV Exportify", &["csv"])
                    .pick_file()
                {
                    match self.load_csv(&file) {
                        Ok(message) => self.set_toast(ctx, message),
                        Err(message) => {
                            self.error = Some(message.clone());
                            self.set_toast(ctx, message);
                        }
                    }
                }
            }
            if styled_button(ui, tr("Charger une playlist démo"), GHOST_BUTTON, !self.running).clicked() {
                self.load_demo();
            }
        });
    }

    fn dropzone(&mut self, ui: &mut egui::Ui) {
        // Aucune bordure : la zone se distingue uniquement par sa nuance de noir,
        // légèrement éclaircie au survol.
        let fill = if self.dropzone_hovered { HIGHLIGHT } else { ELEVATED };
        let (title, hint) = match self.source {
            SourceKind::Spotify | SourceKind::SpotifySync | SourceKind::YoutubeSync => (
                tr("Déposez votre fichier .csv Exportify ici"),
                tr("Track Name • Artist Name(s) • Album Name • Duration (ms) — colonnes détectées automatiquement"),
            ),
            SourceKind::Youtube => (
                tr("Collez le lien d'une playlist YouTube ci-dessus"),
                tr("Ex. https://www.youtube.com/playlist?list=… — titres, durées et miniatures récupérés via yt-dlp"),
            ),
        };
        let response = egui::Frame::none()
            .fill(fill)
            .rounding(Rounding::same(12.0))
            .inner_margin(egui::Margin::same(28.0))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    upload_icon(ui, self.dropzone_hovered);
                    ui.add_space(8.0);
                    ui.label(RichText::new(title).size(16.0).strong().color(WHITE));
                    ui.add_space(4.0);
                    ui.label(RichText::new(hint).size(11.0).color(MUTED));
                });
            })
            .response;
        self.dropzone_hovered = response.hovered();
    }

    /// Carte de la playlist chargée : compteurs et retour au chargement.
    fn playlist_card(&mut self, ui: &mut egui::Ui) {
        let selected = self.selected_rows().count();
        let total = self.rows.len();
        let duration: u64 = self
            .selected_rows()
            .filter_map(|row| row.track.duration_ms)
            .sum();
        let label = self.playlist_label.clone();
        let out_dir = self.out_dir.clone();
        let running = self.running;
        let summary = self.summary;

        section_frame()
            .inner_margin(egui::Margin::same(16.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    album_tile(ui);
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&label).size(18.0).strong().color(WHITE));
                        ui.label(
                            RichText::new(tr_fmt(
                                "{} / {} titres sélectionnés  •  {}  •  {}",
                                &[&selected, &total, &format_total_duration(duration), &out_dir],
                            ))
                            .size(11.0)
                            .color(MUTED),
                        );
                        if let Some(summary) = summary {
                            ui.label(
                                RichText::new(tr_fmt(
                                    "{} réussi(s)  •  {} incertain(s)  •  {} échec(s)",
                                    &[&summary.success, &summary.uncertain, &summary.failed],
                                ))
                                .size(11.0)
                                .color(VIOLET_TEXT),
                            );
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Efface la playlist et réaffiche la zone de dépôt.
                        if styled_button(ui, tr("Charger une autre"), GHOST_BUTTON, !running).clicked() {
                            self.clear();
                        }
                    });
                });
            });
    }

    /// Barre inférieure pleine largeur : statut à gauche, actions à droite.
    fn action_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let selected = self.selected_rows().count();
        let running = self.running;
        let has_report = self.report_dir.clone();
        let sync_mode = matches!(self.source, SourceKind::SpotifySync | SourceKind::YoutubeSync);
        let sync_open = self.sync_open.is_some();
        let sync_loading = self.sync_open.as_ref().is_some_and(|open| open.loading);
        let sync_selected = self.rows.iter().filter(|row| row.selected).count();
        // Téléchargement possible uniquement depuis une playlist ouverte dont
        // les titres manquants sont chargés (aucune synchro automatique).
        let sync_can_download = sync_open && !sync_loading && sync_selected > 0;
        // Lancement possible dès qu'une playlist est chargée ou qu'un lien est saisi.
        let can_start = selected > 0 || !self.url.trim().is_empty();
        ui.horizontal(|ui| {
            // Statut, précédé d'une pastille colorée.
            let dot = if running { SKY } else { VIOLET };
            let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
            ui.painter().circle_filled(rect.center(), 4.5, dot);
            let status = if running {
                if sync_mode {
                    tr("Synchronisation en cours…")
                } else {
                    tr("Téléchargement en cours…")
                }
            } else {
                tr("Prêt — Aucun téléchargement en cours")
            };
            ui.label(RichText::new(status).size(12.0).color(WHITE));

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if running {
                    if styled_button(ui, tr("Arrêter le téléchargement"), danger_button(), true)
                        .clicked()
                    {
                        self.confirm_stop = true;
                    }
                } else if sync_mode {
                    if sync_open
                        && styled_button(
                            ui,
                            tr("Télécharger"),
                            PRIMARY_BUTTON,
                            sync_can_download,
                        )
                        .clicked()
                    {
                        self.start(ctx);
                    }
                } else if styled_button(ui, tr("Lancer le téléchargement"), PRIMARY_BUTTON, can_start)
                    .clicked()
                {
                    self.start(ctx);
                }
                if styled_button(ui, tr("Ouvrir le dossier"), GHOST_BUTTON, has_report.is_some())
                    .clicked()
                {
                    if let Some(dir) = &has_report {
                        open_in_file_manager(dir);
                    }
                }
            });
        });
    }

    /// Pop-up de confirmation avant d'interrompre le téléchargement en cours.
    fn confirm_stop_modal(&mut self, ctx: &egui::Context) {
        if !self.confirm_stop {
            return;
        }
        egui::Window::new(tr("Arrêter le téléchargement"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(tr("Êtes-vous sûr de vouloir arrêter le téléchargement ?"))
                        .size(13.0)
                        .color(WHITE),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(tr("Les pistes déjà terminées sont conservées."))
                        .size(11.0)
                        .color(MUTED),
                );
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if styled_button(ui, tr("Oui, arrêter"), danger_button(), true).clicked() {
                        self.cancel.cancel();
                        self.confirm_stop = false;
                        self.set_toast(ctx, tr("Arrêt demandé : les pistes en cours se terminent."));
                    }
                    if styled_button(ui, tr("Annuler"), GHOST_BUTTON, true).clicked() {
                        self.confirm_stop = false;
                    }
                });
            });
    }

    /// Page « Paramètres » : choix de la langue et accès au projet GitHub.
    ///
    /// Présentée comme une fenêtre modale, indépendante des réglages d'export de
    /// la barre latérale. Le clic sur la croix de la fenêtre referme la page.
    fn settings_page(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        // Tout changement de langue est enregistré une seule fois, après le
        // rendu : les réglages survivent ainsi au prochain lancement.
        let mut changed = false;
        let mut open = true;
        egui::Window::new(tr("Paramètres"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .default_width(520.0)
            .min_width(520.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(660.0)
                    .show(ui, |ui| {
                        ui.label(RichText::new(tr("Langue")).size(11.0).color(MUTED));
                        egui::ComboBox::from_id_salt("language")
                            .width(ui.available_width())
                            .selected_text(current_lang().label())
                            .show_ui(ui, |ui| {
                                for lang in Lang::ALL {
                                    if ui
                                        .selectable_label(current_lang() == lang, lang.label())
                                        .clicked()
                                    {
                                        set_lang(lang);
                                        changed = true;
                                    }
                                }
                            });

                        ui.add_space(14.0);
                        ui.label(RichText::new(tr("À propos")).size(11.0).color(MUTED));
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(tr(
                                "Développé par Baptiste Garay (Montpellier — enseignant en informatique, développeur, maintenance informatique).",
                            ))
                            .size(12.0)
                            .color(MUTED),
                        );
                        ui.add_space(12.0);
                        if styled_button(ui, tr("Voir sur GitHub"), PRIMARY_BUTTON, true).clicked() {
                            open_url(GITHUB_URL);
                        }

                        // Connexion Spotify (BYO API, lecture seule) : réglée ici,
                        // au même endroit que la langue et le lien du projet.
                        ui.add_space(18.0);
                        self.spotify_sync_config(ui, ctx);
                    });
            });
        if changed {
            self.save_settings();
        }
        if !open {
            self.settings_open = false;
        }
    }

    /// Popup d'avertissement lorsque l'application Spotify approche de sa limite
    /// de validité (180 jours en mode développement).
    fn api_expiry_notice(&mut self, ctx: &egui::Context) {
        if self.api_warning_dismissed || !self.spotify_sync.is_connected() {
            return;
        }
        let Some(created_at) = self.spotify_sync.api_created_at else {
            return;
        };
        let days = days_until_api_expiry(created_at);
        if days > SPOTIFY_APP_WARN_DAYS {
            return;
        }

        let mut open = true;
        egui::Window::new(tr("Application Spotify bientôt expirée"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_TOP, egui::Vec2::new(0.0, 90.0))
            .default_width(380.0)
            .show(ctx, |ui| {
                let (text, color) = if days <= 0 {
                    (
                        tr(
                            "Votre application Spotify a atteint 180 jours : recréez-la, puis reconnectez-vous.",
                        )
                        .to_string(),
                        RED,
                    )
                } else {
                    (
                        tr_fmt(
                            "Il ne reste que {} jour(s) avant de devoir recréer votre application Spotify (limite de 180 jours).",
                            &[&days],
                        ),
                        AMBER,
                    )
                };
                ui.label(RichText::new(text).size(12.0).color(color));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if styled_button(ui, tr("Ouvrir les Paramètres"), GHOST_BUTTON, true).clicked() {
                        self.settings_open = true;
                        self.api_warning_dismissed = true;
                    }
                    if styled_button(ui, tr("J'ai compris"), PRIMARY_BUTTON, true).clicked() {
                        self.api_warning_dismissed = true;
                    }
                });
            });
        if !open {
            self.api_warning_dismissed = true;
        }
    }

    fn progress(&mut self, ui: &mut egui::Ui) {
        let markers_running = self.markers_running;
        // Pendant le marquage, la barre (à 100 % une fois le téléchargement
        // terminé) sert à montrer l'avancement du placement des hot cues.
        let (status, done, total) = if markers_running {
            (
                tr("Progression Marqueurs"),
                self.markers_done,
                self.markers_total,
            )
        } else {
            let status = if self.running {
                tr("Téléchargement en cours…")
            } else if self.summary.is_some() {
                tr("Export terminé")
            } else {
                tr("Prêt")
            };
            (status, self.done, self.total.max(self.rows.len()))
        };
        let fraction = if total == 0 {
            0.0
        } else {
            (done as f32 / total as f32).clamp(0.0, 1.0)
        };
        let percent = (fraction * 100.0).round() as u32;
        let counter = if markers_running {
            tr_fmt("{} / {} marqués ({}%)", &[&done, &total, &percent])
        } else {
            tr_fmt("{} / {} terminés ({}%)", &[&done, &total, &percent])
        };

        section_frame()
            .inner_margin(egui::Margin::same(16.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(status).size(12.0).color(WHITE));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(counter).size(11.0).color(MUTED));
                    });
                });
                ui.add_space(6.0);
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .fill(VIOLET)
                        .rounding(Rounding::same(4.0))
                        .desired_height(6.0)
                        .animate(markers_running || self.running),
                );
            });
    }

    fn track_table(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let running = self.running;
        let total = self.rows.len();
        let selected = self.rows.iter().filter(|row| row.selected).count();
        let mut all_selected = total > 0 && selected == total;
        let mut toggle_all = false;
        // Les cellules ne peuvent pas modifier `self.rows` pendant l'itération :
        // les actions sont différées puis appliquées après le rendu.
        let mut actions: Vec<RowAction> = Vec::new();
        // Emprunts disjoints le temps du rendu : les lignes (mutables) et le
        // cache de miniatures (lecture seule).
        let rows = &mut self.rows;
        let thumbnail_cache = &self.thumbnails;
        let mut thumbnail_requests: Vec<ThumbnailRequest> = Vec::new();

        section_frame()
            .inner_margin(egui::Margin::same(16.0))
            .show(ui, |ui| {
                // C'est la **seule** section défilante : elle prend toute la
                // hauteur restante de la fenêtre et son contenu défile en
                // interne, sans déplacer les sections du dessus.
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        egui::Grid::new("tracks")
                            .num_columns(9)
                            .striped(true)
                            .min_col_width(24.0)
                            .spacing([8.0, 8.0])
                            .show(ui, |ui| {
                                if ui
                                    .add_enabled(!running, egui::Checkbox::new(&mut all_selected, ""))
                                    .changed()
                                {
                                    toggle_all = true;
                                }
                                header_label(ui, tr("SOURCE"));
                                header_label(ui, "#");
                                header_label(ui, tr("TITRE / ARTISTE"));
                                header_label(ui, tr("ALBUM"));
                                header_label(ui, tr("DURÉE"));
                                header_label(ui, tr("STATUT"));
                                header_label(ui, tr("FICHIER"));
                                elastic_column(ui);
                                ui.end_row();

                                for (index, row) in rows.iter_mut().enumerate() {
                                    ui.add_enabled(!running, egui::Checkbox::new(&mut row.selected, ""));
                                    // Colonne dédiée à la miniature : l'espace est réservé
                                    // dès le départ, son arrivée ne décale donc aucune
                                    // colonne vers la droite.
                                    if let Some(request) = thumbnail_cell(ui, row, thumbnail_cache) {
                                        thumbnail_requests.push(request);
                                    }
                                    ui.label(
                                        RichText::new(format!("{:02}", row.track.position))
                                            .size(11.0)
                                            .color(MUTED),
                                    );
                                    ui.vertical(|ui| {
                                        let title = if row.track.title.is_empty() {
                                            "—"
                                        } else {
                                            row.track.title.as_str()
                                        };
                                        ui.add_sized(
                                            [200.0, 18.0],
                                            egui::Label::new(
                                                RichText::new(title).color(WHITE).size(13.0),
                                            )
                                            .truncate(),
                                        );
                                        let artists = row.track.artist_line();
                                        if !artists.is_empty() {
                                            ui.add_sized(
                                                [200.0, 15.0],
                                                egui::Label::new(
                                                    RichText::new(artists).size(11.0).color(MUTED),
                                                )
                                                .truncate(),
                                            );
                                        }
                                    });
                                    let album = match row.track.album.as_deref() {
                                        Some(album) if !album.is_empty() => album,
                                        _ => "—",
                                    };
                                    ui.add_sized(
                                        [110.0, 18.0],
                                        egui::Label::new(
                                            RichText::new(album).size(12.0).color(MUTED),
                                        )
                                        .truncate(),
                                    );
                                    ui.label(
                                        RichText::new(format_duration(row.track.duration_ms))
                                            .size(12.0)
                                            .color(MUTED),
                                    );
                                    status_cell(ui, row);
                                    row_actions(ui, row, index, running, &mut actions);
                                    elastic_column(ui);
                                    ui.end_row();
                                }
                            });
                    });
            });

        if toggle_all {
            for row in &mut self.rows {
                row.selected = all_selected;
            }
        }

        for action in actions {
            match action {
                RowAction::Open(path) => open_path(&path),
                RowAction::Redownload(index) => self.spawn_redownload(ctx, index),
            }
        }

        for request in thumbnail_requests {
            if self.thumbnail_requests.insert(request.id.clone()) {
                self.spawn_thumbnail(ctx, request.id, request.url);
            }
        }
    }

    /// Re-télécharge une piste unique et remplace son fichier.
    fn spawn_redownload(&mut self, ctx: &egui::Context, index: usize) {
        if self.running {
            return;
        }
        let Some(row) = self.rows.get(index) else {
            return;
        };
        if row.busy {
            return;
        }
        let track = row.track.clone();
        let position = track.position;
        let playlist_name = self.playlist_label.clone();
        let config = self.build_config();
        let sender = self.sender.clone();
        let cancel = self.cancel.clone();
        let ctx = ctx.clone();

        let row = &mut self.rows[index];
        row.busy = true;
        row.stage = TrackStage::Searching;

        self.runtime.spawn(async move {
            let message = run_single_job(playlist_name, track, config, cancel, position).await;
            let _ = sender.send(message);
            ctx.request_repaint();
        });
    }

    /// Marque chaque fichier présent localement : analyse du premier beat puis
    /// écriture d'un hot cue Serato (avec sauvegarde `.bak` préalable).
    ///
    /// Les modèles de détection de beats sont chargés une seule fois pour toute
    /// la playlist, puis tous les fichiers sont traités dans une même tâche
    /// bloquante (hors du fil de rendu).
    fn spawn_markers(&mut self, ctx: &egui::Context) {
        if self.markers_running || self.running {
            return;
        }
        let paths: Vec<PathBuf> = self
            .rows
            .iter()
            .filter_map(|row| row.output_path.as_deref())
            .filter(|path| Path::new(path).is_file())
            .map(PathBuf::from)
            .collect();
        if paths.is_empty() {
            return;
        }
        self.markers_running = true;
        self.markers_done = 0;
        self.markers_total = paths.len();
        let sender = self.sender.clone();
        let ctx = ctx.clone();

        self.runtime.spawn(async move {
            let progress_sender = sender.clone();
            let progress_ctx = ctx.clone();
            let message = tokio::task::spawn_blocking(move || {
                // Retour d'avancement depuis le fil bloquant : chaque fichier
                // traité met à jour la barre de progression de l'interface.
                let on_progress = move |done: usize, total: usize| {
                    let _ = progress_sender.send(WorkerMessage::MarkersProgress { done, total });
                    progress_ctx.request_repaint();
                };
                match trackwee::serato::write_first_hot_cues(&paths, on_progress) {
                    Ok(outcome) => WorkerMessage::MarkersDone {
                        written: outcome.written,
                        failed: outcome.failed,
                        error: None,
                    },
                    Err(error) => WorkerMessage::MarkersDone {
                        written: 0,
                        failed: 0,
                        error: Some(describe_error(&error)),
                    },
                }
            })
            .await
            .unwrap_or(WorkerMessage::MarkersDone {
                written: 0,
                failed: 0,
                error: Some(tr("Marqueur : traitement interrompu.").to_string()),
            });
            let _ = sender.send(message);
            ctx.request_repaint();
        });
    }

    /// Télécharge puis décode la miniature d'une vidéo en tâche de fond.
    ///
    /// Le décodage (JPEG → RGBA) ne peut pas s'exécuter sur le fil d'interface :
    /// il est fait hors ligne de rendu puis transmis comme message.
    fn spawn_thumbnail(&mut self, ctx: &egui::Context, id: String, url: String) {
        let sender = self.sender.clone();
        let ctx = ctx.clone();
        // Dossier de la playlist ouverte : sert de cache disque pour la vignette.
        let dir = self.current_output_dir.clone();
        self.runtime.spawn(async move {
            let cache_path = dir
                .as_ref()
                .map(|dir| Path::new(dir).join(THUMBNAIL_DIR).join(format!("{id}.jpg")));

            // 1) Cache disque d'abord : réparer une miniature ne fait aucun réseau.
            if let Some(path) = &cache_path {
                if let Ok(bytes) = tokio::fs::read(path).await {
                    if let Some((size, pixels)) = decode_thumbnail(&bytes) {
                        let _ = sender.send(WorkerMessage::Thumbnail { id, size, pixels });
                        ctx.request_repaint();
                    }
                    return;
                }
            }

            // 2) Téléchargement réseau (première mise en cache).
            let client = match reqwest::Client::builder()
                .user_agent("trackwee/0.1")
                .timeout(Duration::from_secs(15))
                .build()
            {
                Ok(client) => client,
                Err(_) => return,
            };
            let bytes = match client.get(&url).send().await {
                Ok(response) if response.status().is_success() => match response.bytes().await {
                    Ok(bytes) => bytes,
                    Err(_) => return,
                },
                _ => return,
            };

            // 3) Écriture du cache disque (au mieux), puis envoi de la texture.
            if let Some(path) = &cache_path {
                if let Some(parent) = path.parent() {
                    let _ = tokio::fs::create_dir_all(parent).await;
                }
                let _ = tokio::fs::write(path, &bytes).await;
            }
            let Some((size, pixels)) = decode_thumbnail(&bytes) else {
                return;
            };
            let _ = sender.send(WorkerMessage::Thumbnail { id, size, pixels });
            ctx.request_repaint();
        });
    }

    /// (Re)charge les miniatures manquantes de la playlist ouverte.
    ///
    /// S'appuie sur le cache disque du dossier (`.thumbnails`) : une vignette
    /// absente est re-téléchargée puis écrite. Les fichiers audio ne sont
    /// **jamais** touchés — seule la vignette est concernée.
    fn spawn_thumbnail_repair(&mut self, ctx: &egui::Context) {
        let requests: Vec<(String, String)> = self
            .rows
            .iter()
            .filter_map(|row| {
                let source = row.source_url.as_deref()?;
                let id = youtube_video_id(source)?;
                if self.thumbnails.contains_key(&id) {
                    return None;
                }
                let url = thumbnail_url(&id);
                Some((id, url))
            })
            .collect();

        if requests.is_empty() {
            self.set_toast(ctx, tr("Toutes les miniatures sont déjà disponibles."));
            return;
        }
        let mut count = 0usize;
        for (id, url) in requests {
            // Force une nouvelle tentative : on oublie la demande précédente.
            self.thumbnail_requests.remove(&id);
            if self.thumbnail_requests.insert(id.clone()) {
                self.spawn_thumbnail(ctx, id, url);
                count += 1;
            }
        }
        self.set_toast(
            ctx,
            tr_fmt("{} miniature(s) en cours de réparation.", &[&count]),
        );
    }

    fn show_toast(&mut self, ctx: &egui::Context) {
        let Some(message) = self.toast.clone() else {
            return;
        };
        let now = ctx.input(|input| input.time);
        if now > self.toast_until {
            self.toast = None;
            return;
        }
        egui::Area::new(egui::Id::new("toast"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-18.0, -18.0))
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(HIGHLIGHT)
                    .rounding(Rounding::same(8.0))
                    .inner_margin(egui::Margin::symmetric(14.0, 10.0))
                    .show(ui, |ui| {
                        ui.label(RichText::new(&message).size(12.0).color(WHITE));
                    });
            });
        ctx.request_repaint_after(Duration::from_millis(250));
    }

    /// Récupère le premier fichier déposé sur la fenêtre.
    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .find_map(|file| file.path.clone())
        });
        let Some(path) = dropped else {
            return;
        };
        if is_csv(&path) {
            match self.load_csv(&path) {
                Ok(message) => self.set_toast(ctx, message),
                Err(message) => {
                    self.error = Some(message.clone());
                    self.set_toast(ctx, message);
                }
            }
        } else {
            self.set_toast(ctx, tr("Seuls les fichiers .csv Exportify sont acceptés."));
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_dropped_files(ctx);
        self.drain(ctx);

        // Zone de notification : actions du menu et passage en arrière-plan
        // lorsque la fenêtre est fermée.
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        self.handle_tray(ctx);

        // macOS : la barre de titre native réinitialise sa géométrie à chaque
        // remise en page (redimensionnement…). On rapplique donc le léger écart
        // des boutons et l'alignement du titre ; l'opération est idempotente
        // (voir `sync_macos_titlebar`).
        #[cfg(target_os = "macos")]
        sync_macos_titlebar();

        // macOS : le système fournit la barre de titre et les « feux tricolores »
        // (voir `run`). La barre maison ne sert que là où la fenêtre est sans
        // décorations natives (Windows/Linux).
        if !cfg!(target_os = "macos") {
            egui::TopBottomPanel::top("title_bar")
                .exact_height(34.0)
                .frame(egui::Frame::none().fill(BASE))
                .show(ctx, |ui| self.title_bar(ui, ctx));
        }

        // Barre inférieure pleine largeur : statut à gauche, action à droite.
        // Déclarée avant la barre latérale pour couvrir toute la largeur.
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                egui::Frame::none()
                    .fill(BASE)
                    .inner_margin(egui::Margin::symmetric(12.0, 8.0)),
            )
            .show(ctx, |ui| self.action_bar(ui, ctx));

        // Barre latérale : marge égale à l'écart uniforme sur les bords, et un
        // demi-écart à droite (complété par le panneau central) pour que la
        // distance entre les deux panneaux vaille elle aussi [`SECTION_GAP`].
        egui::SidePanel::left("sidebar")
            .exact_width(310.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::none()
                    .fill(BASE)
                    .inner_margin(egui::Margin {
                        left: SECTION_GAP,
                        right: SECTION_GAP / 2.0,
                        top: SECTION_GAP + TITLEBAR_INSET + CONTENT_TOP_GAP,
                        bottom: SECTION_GAP,
                    }),
            )
            .show(ctx, |ui| self.sidebar(ui, ctx));

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BASE)
                    .inner_margin(egui::Margin {
                        left: SECTION_GAP / 2.0,
                        right: SECTION_GAP,
                        top: SECTION_GAP + TITLEBAR_INSET + CONTENT_TOP_GAP,
                        bottom: SECTION_GAP,
                    }),
            )
            .show(ctx, |ui| self.main_panel(ui, ctx));

        // Sans décorations natives, le redimensionnement du système disparaît :
        // ces zones invisibles sur les bords le rétablissent (Windows/Linux).
        if !cfg!(target_os = "macos") {
            resize_handles(ctx);
        }

        self.show_toast(ctx);
        self.confirm_stop_modal(ctx);
        self.settings_page(ctx);
        self.api_expiry_notice(ctx);

        if self.running {
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        // Arrêt demandé depuis la zone de notification : l'icône a déjà été
        // retirée (voir `remove_tray_icon`). Sous Windows, on garantit la fin
        // du processus — sans quoi il peut rester en vie et laisser l'icône en
        // place, une relance ajoutant alors une seconde icône.
        #[cfg(target_os = "windows")]
        if self.tray_quit {
            std::process::exit(0);
        }
    }
}

/// Boucle de traitement exécutée hors du fil d'interface.
async fn run_job(
    source: PlaylistSource,
    config: PipelineConfig,
    cancel: CancellationToken,
    sender: mpsc::UnboundedSender<WorkerMessage>,
) -> WorkerMessage {
    let provider_config = ProviderConfig::from_env();
    let registry = match registry_from_config(&provider_config, config.format).await {
        Ok(registry) => Arc::new(registry),
        Err(error) => return WorkerMessage::Failed(describe_error(&error)),
    };
    if registry.is_empty() {
        return WorkerMessage::Failed(tr(NO_PROVIDER_HELP).to_string());
    }

    let playlist = match source {
        PlaylistSource::Memory(playlist) => playlist,
        PlaylistSource::Youtube(url) => {
            let client = YouTubeClient::from_env();
            match client.fetch_playlist(&url).await {
                Ok(playlist) => playlist,
                Err(error) => return WorkerMessage::Failed(describe_error(&error)),
            }
        }
        PlaylistSource::Spotify(url) => {
            let client = match SpotifyClient::new(Credentials::from_env().ok()) {
                Ok(client) => client,
                Err(error) => return WorkerMessage::Failed(describe_error(&error)),
            };
            match client.fetch_playlist(&url).await {
                Ok(playlist) => playlist,
                Err(error) => return WorkerMessage::Failed(describe_error(&error)),
            }
        }
    };

    // Relaie les événements du pipeline vers l'interface.
    let (event_tx, mut event_rx) = mpsc::unbounded_channel::<PipelineEvent>();
    let forward_sender = sender.clone();
    let forwarder = tokio::spawn(async move {
        while let Some(event) = event_rx.recv().await {
            let _ = forward_sender.send(WorkerMessage::Event(event));
        }
    });

    let pipeline = match Pipeline::new(config, registry, Some(event_tx), cancel) {
        Ok(pipeline) => pipeline,
        Err(error) => return WorkerMessage::Failed(describe_error(&error)),
    };

    let result = pipeline.run(&playlist).await;
    drop(pipeline);
    let _ = forwarder.await;

    match result {
        Ok(report) => WorkerMessage::Finished {
            report_dir: report.output_dir,
            summary: report.summary,
        },
        Err(error) => WorkerMessage::Failed(describe_error(&error)),
    }
}

/// Re-télécharge une piste unique et signale le remplacement à l'interface.
///
/// Toute erreur bloquante est transformée en `TrackReplaced` en échec afin que
/// la ligne concernée soit systématiquement remise à l'état repos.
async fn run_single_job(
    playlist_name: String,
    track: Track,
    config: PipelineConfig,
    cancel: CancellationToken,
    position: u32,
) -> WorkerMessage {
    let failure = |detail: String| WorkerMessage::TrackReplaced {
        position,
        status: TrackStatus::Failed,
        path: None,
        source_url: None,
        diagnostic: Some(detail),
    };

    let provider_config = ProviderConfig::from_env();
    let registry = match registry_from_config(&provider_config, config.format).await {
        Ok(registry) => Arc::new(registry),
        Err(error) => return failure(describe_error(&error)),
    };
    if registry.is_empty() {
        return failure(tr(NO_PROVIDER_HELP).to_string());
    }

    let pipeline = match Pipeline::new(config, registry, None, cancel) {
        Ok(pipeline) => pipeline,
        Err(error) => return failure(describe_error(&error)),
    };

    match pipeline.run_single(&playlist_name, &track, false).await {
        Ok(report) => WorkerMessage::TrackReplaced {
            position,
            status: report.status,
            path: report.output_path,
            source_url: report.source_url,
            diagnostic: report.diagnostic,
        },
        Err(error) => failure(describe_error(&error)),
    }
}

/// Horodatage Unix courant (secondes).
fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Jours restants avant que l'application Spotify ne doive être recréée.
///
/// Peut être négatif une fois la limite dépassée. Renvoie la validité pleine si
/// l'horodatage de création est inconnu (cas d'un ancien réglage sans compteur).
fn days_until_api_expiry(created_at: u64) -> i64 {
    let elapsed_days = (unix_now().saturating_sub(created_at) / 86_400) as i64;
    SPOTIFY_APP_LIFETIME_DAYS - elapsed_days
}

/// Compte les fichiers audio d'un dossier de playlist (diff local approximatif).
///
/// Renvoie le nombre de fichiers et le fait que le dossier existe déjà.
fn local_audio_count(dir: &Path, extension: &str) -> (usize, bool) {
    if !dir.is_dir() {
        return (0, false);
    }
    let count = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| {
                    entry
                        .path()
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .map_or(false, |ext| ext.eq_ignore_ascii_case(extension))
                })
                .count()
        })
        .unwrap_or(0);
    (count, true)
}

/// Liste récursive des fichiers audio d'un dossier : `(chemin absolu, taille)`.
///
/// La récursion couvre les rangements en sous-dossiers (`Artiste/`, `Album/`…).
fn scan_audio_files(dir: &Path, extension: &str) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    collect_audio_files(dir, extension, &mut out);
    out
}

fn collect_audio_files(dir: &Path, extension: &str, out: &mut Vec<(PathBuf, u64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_audio_files(&path, extension, out);
        } else if path
            .extension()
            .and_then(|ext| ext.to_str())
            .map_or(false, |ext| ext.eq_ignore_ascii_case(extension))
        {
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            out.push((path, size));
        }
    }
}

/// Signature d'un dossier : noms **relatifs** + tailles des fichiers audio.
fn directory_signature(dir: &Path, files: &[(PathBuf, u64)]) -> String {
    content_signature(files.iter().map(|(path, size)| {
        let name = path
            .strip_prefix(dir)
            .unwrap_or(path)
            .to_string_lossy()
            .to_string();
        (name, *size)
    }))
}

/// Clé de comparaison robuste : minuscules, sans ponctuation ni espaces.
fn normalize_key(value: &str) -> String {
    value
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Clé d'appariement d'une piste : « premier artiste + titre » normalisés.
fn track_key(title: &str, artists: &[String]) -> String {
    let artist = artists.first().map(String::as_str).unwrap_or("");
    normalize_key(&format!("{artist} {title}"))
}

/// Construit l'entrée d'inventaire d'un fichier local, vignette comprise.
fn ledger_track(
    dir: &Path,
    path: &Path,
    size: u64,
    title: &str,
    artists: &[String],
    source_url: Option<String>,
) -> LedgerTrack {
    let file_name = path
        .strip_prefix(dir)
        .unwrap_or(path)
        .to_string_lossy()
        .to_string();
    let (thumb_path, thumb_status) = thumbnail_cache_state(dir, source_url.as_deref());
    LedgerTrack {
        title: title.to_string(),
        artists: artists.to_vec(),
        file_name,
        size,
        source_url,
        thumb_path,
        thumb_status,
    }
}

/// Chemin relatif et état de la vignette d'une piste dans le cache disque.
fn thumbnail_cache_state(dir: &Path, source_url: Option<&str>) -> (Option<String>, ThumbStatus) {
    let Some(id) = source_url.and_then(trackwee::youtube::video_id_from_url) else {
        return (None, ThumbStatus::NotApplicable);
    };
    let relative = format!("{THUMBNAIL_DIR}/{id}.jpg");
    let status = if dir.join(&relative).is_file() {
        ThumbStatus::Ok
    } else {
        ThumbStatus::Missing
    };
    (Some(relative), status)
}

/// Renvoie un jeton d'accès valide (rafraîchi au besoin) ainsi que le nouveau
/// jeu de jetons lorsque le rafraîchissement a bien eu lieu.
async fn valid_access_token(
    creds: &SyncCreds,
) -> Result<(String, Option<spotify_oauth::TokenSet>)> {
    let now = unix_now();
    if let Some(token) = &creds.access_token {
        if creds.expires_at > now {
            return Ok((token.clone(), None));
        }
    }
    let refresh = creds
        .refresh_token
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| Error::OAuth("aucun jeton de rafraîchissement disponible".to_string()))?;
    let http = spotify_oauth::http_client()?;
    let set = spotify_oauth::refresh_access_token(
        &http,
        &creds.client_id,
        creds.client_secret.as_deref(),
        refresh,
    )
    .await?;
    Ok((set.access_token.clone(), Some(set)))
}

/// Récupère les playlists du compte connecté (métadonnées seules) et calcule le
/// diff local (dossier existant, nombre de fichiers présents).
async fn run_sync_playlists(
    creds: SyncCreds,
    root: PathBuf,
    ascii: bool,
    extension: String,
    sender: mpsc::UnboundedSender<WorkerMessage>,
) -> WorkerMessage {
    let (token, refreshed) = match valid_access_token(&creds).await {
        Ok(value) => value,
        Err(error) => return WorkerMessage::AuthFailed(describe_error(&error)),
    };
    if let Some(set) = refreshed {
        let _ = sender.send(WorkerMessage::TokenReady {
            access_token: set.access_token,
            refresh_token: set.refresh_token,
            expires_at: set.expires_at,
        });
    }

    let client = match SpotifyClient::with_access_token(token) {
        Ok(client) => client,
        Err(error) => return WorkerMessage::AuthFailed(describe_error(&error)),
    };
    match client.list_user_playlists().await {
        Ok(playlists) => {
            let data = playlists
                .into_iter()
                .map(|info| {
                    let dir = root.join(fs_organizer::playlist_directory_name(&info.name, ascii));
                    let (local_count, folder_exists) = local_audio_count(&dir, &extension);
                    SyncPlaylistData {
                        info,
                        local_count,
                        folder_exists,
                    }
                })
                .collect();
            WorkerMessage::SyncPlaylistsLoaded(data)
        }
        Err(error) => WorkerMessage::AuthFailed(describe_error(&error)),
    }
}

/// Vérifie les playlists YouTube sauvegardées : résout chaque lien via yt-dlp
/// (nom, titres) puis calcule le diff local (dossier existant, fichiers audio
/// présents). Une playlist en échec conserve son ancien nom et porte son erreur,
/// sans bloquer la vérification des autres.
async fn run_youtube_playlists(
    entries: Vec<(String, String)>,
    root: PathBuf,
    ascii: bool,
    extension: String,
) -> WorkerMessage {
    let client = YouTubeClient::from_env();
    let mut data = Vec::with_capacity(entries.len());
    for (id, url) in entries {
        match client.fetch_playlist(&url).await {
            Ok(playlist) => {
                let dir = root.join(fs_organizer::playlist_directory_name(&playlist.name, ascii));
                let (local_count, folder_exists) = local_audio_count(&dir, &extension);
                data.push(YoutubeSyncData {
                    id,
                    name: Some(playlist.name),
                    total: playlist.tracks.len(),
                    local_count,
                    folder_exists,
                    error: None,
                });
            }
            Err(error) => data.push(YoutubeSyncData {
                id,
                name: None,
                total: 0,
                local_count: 0,
                folder_exists: false,
                error: Some(describe_error(&error)),
            }),
        }
    }
    WorkerMessage::YouTubePlaylistsResolved(data)
}

/// Ouvre une playlist YouTube sauvegardée : résout ses titres via yt-dlp puis
/// compose la vue détaillée avec les **mêmes garde-fous** que Spotify Sync
/// (dossier réel retrouvé par le registre, inventaire local, jamais de
/// suppression automatique) grâce à [`open_playlist_result`].
async fn run_open_youtube_playlist(
    id: String,
    url: String,
    config: PipelineConfig,
    existing: Option<PlaylistLedger>,
) -> WorkerMessage {
    let client = YouTubeClient::from_env();
    let playlist = match client.fetch_playlist(&url).await {
        Ok(playlist) => playlist,
        Err(error) => return WorkerMessage::YouTubeFailed(describe_error(&error)),
    };
    open_playlist_result(id, playlist, config, existing)
}

/// Ouvre une playlist : récupère ses pistes via l'API et renvoie **toutes** les
/// pistes avec leur état local. Les fichiers déjà présents dans le dossier
/// restent affichés (statut lu dans le dernier rapport d'exécution) pour pouvoir
/// être écoutés ou remplacés ; les seuls manquants sont marqués à télécharger.
///
/// Le dossier réel est retrouvé grâce au registre (`root_path`, signature) :
/// un dossier renommé ou déplacé est réassocié sans re-télécharger. Les fichiers
/// locaux absents de la playlist sont injectés en « Local / Hors sync » et un mp3
/// renommé est apparié par ses tags internes plutôt que dupliqué.
async fn run_open_playlist(
    info: UserPlaylistInfo,
    creds: SyncCreds,
    config: PipelineConfig,
    existing: Option<PlaylistLedger>,
    sender: mpsc::UnboundedSender<WorkerMessage>,
) -> WorkerMessage {
    let (token, refreshed) = match valid_access_token(&creds).await {
        Ok(value) => value,
        Err(error) => return WorkerMessage::AuthFailed(describe_error(&error)),
    };
    if let Some(set) = refreshed {
        let _ = sender.send(WorkerMessage::TokenReady {
            access_token: set.access_token,
            refresh_token: set.refresh_token,
            expires_at: set.expires_at,
        });
    }

    let client = match SpotifyClient::with_access_token(token) {
        Ok(client) => client,
        Err(error) => return WorkerMessage::AuthFailed(describe_error(&error)),
    };
    let playlist = match client.fetch_via_api(&info.id).await {
        Ok(playlist) => playlist,
        Err(error) => return WorkerMessage::AuthFailed(describe_error(&error)),
    };

    open_playlist_result(info.id, playlist, config, existing)
}

/// Compose la vue détaillée d'une playlist résolue (Spotify **ou** YouTube).
///
/// Mêmes garde-fous pour les deux sources — dossier réel retrouvé par le
/// registre (root_path, signature), appariement par tags/nom, inventaire
/// « Local / Hors sync » et jamais de suppression automatique — seule la façon
/// d'obtenir les métadonnées diffère (API Spotify ou yt-dlp).
fn open_playlist_result(
    playlist_id: String,
    playlist: Playlist,
    config: PipelineConfig,
    existing: Option<PlaylistLedger>,
) -> WorkerMessage {
    let extension = config.format.extension().unwrap_or("mp3").to_string();
    let derived_dir = config
        .out_dir
        .join(fs_organizer::playlist_directory_name(
            &playlist.name,
            config.ascii_filenames,
        ));

    // --- Dossier réel : root_path mémorisé, sinon dossier dérivé du nom ---
    let expected_root = existing
        .as_ref()
        .map(|entry| PathBuf::from(&entry.root_path))
        .filter(|path| !path.as_os_str().is_empty());
    let expected_signature = existing
        .as_ref()
        .map(|entry| entry.signature.clone())
        .filter(|signature| !signature.is_empty());

    let (output_dir, folder_state) = match expected_root {
        Some(root) if root.is_dir() => (root, FolderState::Ok),
        Some(_) if derived_dir.is_dir() => {
            // Dossier mémorisé absent mais un dossier au nom courant existe :
            // la signature confirme (ou infirme) qu'il s'agit du même contenu.
            let files = scan_audio_files(&derived_dir, &extension);
            let signature = directory_signature(&derived_dir, &files);
            let confirmed = expected_signature
                .as_deref()
                .is_none_or(|expected| expected == signature);
            let state = if confirmed {
                FolderState::Relocated
            } else {
                FolderState::Missing
            };
            (derived_dir, state)
        }
        Some(_) => (derived_dir, FolderState::Missing),
        None => {
            let state = if derived_dir.is_dir() {
                FolderState::Ok
            } else {
                FolderState::New
            };
            (derived_dir, state)
        }
    };

    // Statuts du dernier rapport, appariés par titre : distingue un fichier sûr
    // (succès) d'une version incertaine (clip, correspondance douteuse), que
    // l'utilisateur voudra remplacer.
    let mut statuses: HashMap<String, (TrackStatus, Option<String>)> = HashMap::new();
    if let Some(report) = Report::load_latest(&output_dir) {
        for entry in report.tracks {
            let uncertain = entry.is_clip || entry.status == TrackStatus::Uncertain;
            let status = if uncertain {
                TrackStatus::Uncertain
            } else {
                entry.status
            };
            statuses.insert(entry.title.trim().to_lowercase(), (status, entry.source_url));
        }
    }

    // --- Inventaire local : appariement par tags puis par nom de fichier ---
    let local_files = scan_audio_files(&output_dir, &extension);
    let mut by_tag: HashMap<String, usize> = HashMap::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for (index, (path, _)) in local_files.iter().enumerate() {
        if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
            by_name.entry(normalize_key(stem)).or_insert(index);
        }
        if let Ok(tags) = trackwee::tagger::read_tags(path) {
            let key = track_key(tags.title.as_deref().unwrap_or(""), &tags.artists);
            if !key.is_empty() {
                by_tag.entry(key).or_insert(index);
            }
        }
    }

    let mut consumed = vec![false; local_files.len()];
    let mut inventory: Vec<LedgerTrack> = Vec::new();
    let mut tracks: Vec<OpenedTrack> = Vec::with_capacity(playlist.tracks.len());

    for track in &playlist.tracks {
        let expected = fs_organizer::track_output_path(&output_dir, track, &config, &extension);
        let mut matched_by_tag = false;
        let mut matched_index: Option<usize> = None;

        if expected.is_file() {
            matched_index = local_files.iter().position(|(path, _)| path == &expected);
        }
        if matched_index.is_none() {
            // Empreinte par tags internes : un mp3 renommé retrouve sa piste.
            let key = track_key(&track.title, &track.artists);
            if let Some(&index) = by_tag.get(&key) {
                if !consumed[index] {
                    matched_index = Some(index);
                    matched_by_tag = true;
                }
            }
        }
        if matched_index.is_none() {
            // Repli par nom de fichier normalisé (nom attendu vs nom local).
            let expected_name = fs_organizer::track_file_name(
                track,
                config.naming,
                &extension,
                config.ascii_filenames,
            );
            let stem = expected_name
                .strip_suffix(&format!(".{extension}"))
                .unwrap_or(&expected_name);
            let key = normalize_key(stem);
            if let Some(&index) = by_name.get(&key) {
                if !consumed[index] {
                    matched_index = Some(index);
                    matched_by_tag = true;
                }
            }
        }

        let (status, report_url) = statuses
            .get(&track.title.trim().to_lowercase())
            .map(|(status, url)| (Some(*status), url.clone()))
            .unwrap_or((None, None));

        let local_path = matched_index.map(|index| {
            consumed[index] = true;
            let (path, size) = &local_files[index];
            inventory.push(ledger_track(
                &output_dir,
                path,
                *size,
                &track.title,
                &track.artists,
                report_url.clone(),
            ));
            path.clone()
        });

        let present = local_path.is_some();
        tracks.push(OpenedTrack {
            track: track.clone(),
            output_path: local_path
                .as_ref()
                .map(|path| path.to_string_lossy().to_string()),
            status: if present { status } else { None },
            source_url: if present { report_url } else { None },
            // L'état « déjà marqué » est lu dans le mp3 lui-même (tag Serato),
            // sans dépendre du rapport d'exécution.
            has_marker: local_path
                .as_deref()
                .is_some_and(|path| trackwee::serato::hot_cue_position(path).is_some()),
            local_untracked: false,
            matched_by_tag: present && matched_by_tag,
        });
    }

    // --- Ajouts manuels : fichiers locaux absents de la playlist Spotify ---
    let mut extra_position = playlist.tracks.len() as u32;
    for (index, (path, size)) in local_files.iter().enumerate() {
        if consumed[index] {
            continue;
        }
        let tags = trackwee::tagger::read_tags(path).unwrap_or_default();
        let title = tags
            .title
            .clone()
            .filter(|value| !value.trim().is_empty())
            .or_else(|| path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string))
            .unwrap_or_else(|| "—".to_string());
        extra_position += 1;
        let track = Track {
            position: extra_position,
            title: title.clone(),
            artists: tags.artists.clone(),
            album: tags.album.clone(),
            duration_ms: tags.duration_ms,
            ..Default::default()
        };
        inventory.push(ledger_track(
            &output_dir,
            path,
            *size,
            &title,
            &tags.artists,
            None,
        ));
        tracks.push(OpenedTrack {
            track,
            output_path: Some(path.to_string_lossy().to_string()),
            status: Some(TrackStatus::Success),
            source_url: None,
            has_marker: trackwee::serato::hot_cue_position(path).is_some(),
            local_untracked: true,
            matched_by_tag: false,
        });
    }

    let ledger = PlaylistLedger {
        playlist_id,
        name: playlist.name.clone(),
        root_path: output_dir.to_string_lossy().to_string(),
        last_synced_at: unix_now(),
        signature: directory_signature(&output_dir, &local_files),
        tracks: inventory,
    };

    WorkerMessage::SyncPlaylistOpened {
        name: playlist.name,
        total: playlist.tracks.len(),
        tracks,
        folder_state,
        ledger,
    }
}

/// Synchronise une playlist en arrière-plan (sans toucher à l'affichage) :
/// calcule le diff local puis télécharge les titres manquants avec le même
/// moteur que l'application, et renvoie le nouveau compteur local.
///
/// Le dossier réel provient du registre (`root_path`) : un dossier renommé ou
/// déplacé est reconnu, mais s'il est introuvable la passe est **mise en pause**
/// (aucun re-téléchargement) au lieu de recréer un dossier et de tout reprendre.
#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn run_auto_sync(
    info: UserPlaylistInfo,
    creds: SyncCreds,
    config: PipelineConfig,
    existing: Option<PlaylistLedger>,
    sender: mpsc::UnboundedSender<WorkerMessage>,
) -> WorkerMessage {
    let id = info.id.clone();
    let name = info.name.clone();
    let done = |local_count: Option<usize>, downloaded: usize, error: Option<String>| {
        WorkerMessage::AutoSyncDone {
            id: id.clone(),
            name: name.clone(),
            local_count,
            downloaded,
            error,
        }
    };

    let (token, refreshed) = match valid_access_token(&creds).await {
        Ok(value) => value,
        Err(error) => return done(None, 0, Some(describe_error(&error))),
    };
    if let Some(set) = refreshed {
        let _ = sender.send(WorkerMessage::TokenReady {
            access_token: set.access_token,
            refresh_token: set.refresh_token,
            expires_at: set.expires_at,
        });
    }

    let client = match SpotifyClient::with_access_token(token) {
        Ok(client) => client,
        Err(error) => return done(None, 0, Some(describe_error(&error))),
    };
    let playlist = match client.fetch_via_api(&info.id).await {
        Ok(playlist) => playlist,
        Err(error) => return done(None, 0, Some(describe_error(&error))),
    };
    auto_sync_resolved(id, name, playlist, config, existing).await
}

/// Synchronise en arrière-plan une playlist YouTube : résout son lien via
/// yt-dlp puis télécharge les titres manquants. Mêmes garde-fous que Spotify
/// Sync (dossier réel issu du registre, pause si introuvable, aucune
/// suppression), via [`auto_sync_resolved`].
#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn run_auto_sync_youtube(
    id: String,
    name: String,
    url: String,
    config: PipelineConfig,
    existing: Option<PlaylistLedger>,
) -> WorkerMessage {
    let client = YouTubeClient::from_env();
    let playlist = match client.fetch_playlist(&url).await {
        Ok(playlist) => playlist,
        Err(error) => {
            return WorkerMessage::AutoSyncDone {
                id,
                name,
                local_count: None,
                downloaded: 0,
                error: Some(describe_error(&error)),
            }
        }
    };
    auto_sync_resolved(id, name, playlist, config, existing).await
}

/// Télécharge les titres manquants d'une playlist déjà résolue (Spotify **ou**
/// YouTube), avec le moteur habituel et les mêmes garde-fous : dossier réel
/// issu du registre, un dossier mémorisé introuvable met la passe en pause
/// (aucun re-téléchargement), et les fichiers locaux surnuméraires ne sont
/// jamais supprimés.
#[cfg(any(target_os = "macos", target_os = "windows"))]
async fn auto_sync_resolved(
    id: String,
    name: String,
    playlist: Playlist,
    config: PipelineConfig,
    existing: Option<PlaylistLedger>,
) -> WorkerMessage {
    let done = |local_count: Option<usize>, downloaded: usize, error: Option<String>| {
        WorkerMessage::AutoSyncDone {
            id: id.clone(),
            name: name.clone(),
            local_count,
            downloaded,
            error,
        }
    };
    let total = playlist.tracks.len();

    // Dossier réel : root_path mémorisé, sinon dossier dérivé du nom courant.
    // Un dossier mémorisé introuvable met la synchro en pause par sécurité.
    let derived_root = config.out_dir.join(fs_organizer::playlist_directory_name(
        &playlist.name,
        config.ascii_filenames,
    ));
    let expected_root = existing
        .as_ref()
        .map(|entry| PathBuf::from(&entry.root_path))
        .filter(|path| !path.as_os_str().is_empty());
    let playlist_root = match expected_root {
        Some(root) if root.is_dir() => root,
        Some(_) => {
            return done(
                None,
                0,
                Some(tr("Dossier introuvable : synchronisation automatique mise en pause.").to_string()),
            );
        }
        None => derived_root,
    };

    // Diff local : titres dont le fichier final est absent du dossier réel.
    let extension = config.format.extension().unwrap_or("mp3").to_string();
    let missing: Vec<Track> = playlist
        .tracks
        .iter()
        .filter(|track| {
            !fs_organizer::track_output_path(&playlist_root, track, &config, &extension).exists()
        })
        .cloned()
        .collect();
    if missing.is_empty() {
        return done(Some(total), 0, None);
    }

    // Téléchargement via le moteur habituel, sans événements d'interface.
    let provider_config = ProviderConfig::from_env();
    let registry = match registry_from_config(&provider_config, config.format).await {
        Ok(registry) => Arc::new(registry),
        Err(error) => {
            return done(Some(total - missing.len()), 0, Some(describe_error(&error)));
        }
    };
    if registry.is_empty() {
        return done(
            Some(total - missing.len()),
            0,
            Some(tr(NO_PROVIDER_HELP).to_string()),
        );
    }

    // Renumérotation séquentielle des titres téléchargés (numéro de piste).
    let playlist_for_run = Playlist {
        name: playlist.name.clone(),
        declared_track_count: Some(total as u32),
        tracks: missing
            .into_iter()
            .enumerate()
            .map(|(offset, mut track)| {
                track.position = offset as u32 + 1;
                track
            })
            .collect(),
        ..Default::default()
    };

    let pipeline = match Pipeline::new(config, registry, None, CancellationToken::new()) {
        Ok(pipeline) => pipeline,
        Err(error) => {
            return done(None, 0, Some(describe_error(&error)));
        }
    };
    match pipeline.run(&playlist_for_run).await {
        Ok(report) => done(
            Some(total - report.summary.failed),
            report.summary.success,
            None,
        ),
        Err(error) => done(None, 0, Some(describe_error(&error))),
    }
}

/// Point d'entrée du mode graphique.
pub fn run(initial: Cli, settings: Settings) -> ExitCode {
    let runtime = match Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!(
                "{}",
                tr_fmt("Impossible de démarrer le runtime asynchrone : {}", &[&error])
            );
            return ExitCode::FAILURE;
        }
    };

    // macOS : winit/eframe gèrent **nativement** les décorations de fenêtre —
    // barre de titre, « feux tricolores », coins arrondis, ombre et survol
    // conformes aux Human Interface Guidelines. On s'appuie donc sur le système
    // et on ne dessine plus de barre de titre maison. Sur Windows/Linux, la
    // fenêtre reste sans décorations natives et conserve la barre maison (rendu
    // inchangé).
    let native_decorations = cfg!(target_os = "macos");
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("TrackWee")
        .with_decorations(native_decorations)
        .with_inner_size([1180.0, 780.0])
        .with_min_inner_size([920.0, 620.0]);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    let result = eframe::run_native(
        "TrackWee",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, runtime, initial, settings)))),
    );

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", tr_fmt("Erreur d'interface : {}", &[&error]));
            ExitCode::FAILURE
        }
    }
}

/// Récupère la fenêtre principale de l'application.
///
/// Sans effet hors macOS (cf. `cfg`).
#[cfg(target_os = "macos")]
unsafe fn macos_main_window() -> Option<*mut objc2::runtime::AnyObject> {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    let app_class = AnyClass::get(c"NSApplication")?;
    let app: *mut AnyObject = msg_send![app_class, sharedApplication];
    if app.is_null() {
        return None;
    }
    let windows: *mut AnyObject = msg_send![app, windows];
    if windows.is_null() {
        return None;
    }
    let count: usize = msg_send![windows, count];
    if count == 0 {
        return None;
    }
    let window: *mut AnyObject = msg_send![windows, objectAtIndex: 0_usize];
    if window.is_null() {
        return None;
    }
    Some(window)
}

/// Ajuste la barre de titre macOS : écarte les « feux tricolores » du coin
/// supérieur gauche **et** aligne le titre sur eux.
///
/// Deux écueils symétriques : les boutons de contrôle collent au coin (≈ 9 pt à
/// gauche, ≈ 5 pt en haut), et le titre reste, lui, centré sur la barre. Si l'on
/// ne descend que les boutons, le titre paraît alors trop haut ; on applique donc
/// le **même** décalage aux deux.
///
/// La géométrie d'origine est mémorisée une seule fois (premier appel, fenêtre
/// déjà créée) ; on y ajoute ensuite toujours le même delta. Réappliquer des
/// positions **absolues** — et non relatives — rend l'opération idempotente : on
/// peut la rappeler à chaque image sans queue de dérive, y compris après une
/// remise en page d'AppKit (redimensionnement, plein écran…) qui réinitialise la
/// barre. Rien n'est modifié tant que l'écart reste sous un demi-point, ce qui
/// évite tout redessin inutile.
///
/// Sans effet hors macOS (cf. `cfg`).
#[cfg(target_os = "macos")]
fn sync_macos_titlebar() {
    use objc2::msg_send;
    use std::sync::OnceLock;

    /// Géométrie d'origine relevée une seule fois.
    struct Base {
        /// Origine de chaque bouton de contrôle (fermer, réduire, agrandir).
        buttons: [(f64, f64); 3],
        /// Ordonnée d'origine du titre, si le champ de texte a été trouvé.
        title_y: Option<f64>,
    }

    static BASE: OnceLock<Base> = OnceLock::new();

    // SAFETY: appels AppKit exécutés sur le fil principal (boucle d'événements
    // de winit) où la fenêtre existe déjà ; chaque pointeur est vérifié.
    unsafe {
        let Some(window) = macos_main_window() else {
            return;
        };
        let base = BASE.get_or_init(|| Base {
            buttons: button_origins(window),
            title_y: title_view(window).map(|view| {
                let frame: NSRect = msg_send![view, frame];
                frame.y
            }),
        });

        // Boutons de contrôle : légèrement écartés du coin supérieur gauche.
        for (index, (x, y)) in base.buttons.iter().copied().enumerate() {
            let Some(button) = window_button(window, index) else {
                continue;
            };
            move_view(
                button,
                NSPoint {
                    x: x + TRAFFIC_LIGHT_DX,
                    y: y + TRAFFIC_LIGHT_DY,
                },
            );
        }

        // Titre : même décalage vertical, pour rester centré sur les boutons.
        if let (Some(title_y), Some(view)) = (base.title_y, title_view(window)) {
            let frame: NSRect = msg_send![view, frame];
            move_view(
                view,
                NSPoint {
                    x: frame.x,
                    y: title_y + TRAFFIC_LIGHT_DY,
                },
            );
        }
    }
}

/// Bouton standard de la fenêtre (`0` fermer, `1` réduire, `2` agrandir).
#[cfg(target_os = "macos")]
unsafe fn window_button(
    window: *mut objc2::runtime::AnyObject,
    index: usize,
) -> Option<*mut objc2::runtime::AnyObject> {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    let button: *mut AnyObject = msg_send![window, standardWindowButton: index];
    (!button.is_null()).then_some(button)
}

/// Origines d'origine des trois boutons de contrôle de la fenêtre.
#[cfg(target_os = "macos")]
unsafe fn button_origins(window: *mut objc2::runtime::AnyObject) -> [(f64, f64); 3] {
    use objc2::msg_send;

    let mut origins = [(0.0_f64, 0.0_f64); 3];
    for (index, origin) in origins.iter_mut().enumerate() {
        if let Some(button) = window_button(window, index) {
            let frame: NSRect = msg_send![button, frame];
            *origin = (frame.x, frame.y);
        }
    }
    origins
}

/// Applique `origin` à la vue, sauf si elle y est déjà (à un demi-point près).
#[cfg(target_os = "macos")]
unsafe fn move_view(view: *mut objc2::runtime::AnyObject, origin: NSPoint) {
    use objc2::msg_send;

    let frame: NSRect = msg_send![view, frame];
    if (frame.x - origin.x).abs() > 0.5 || (frame.y - origin.y).abs() > 0.5 {
        let _: () = msg_send![view, setFrameOrigin: origin];
    }
}

/// Retrouve le champ de texte affichant le titre dans la barre de titre native.
///
/// AppKit n'expose pas ce champ : on le cherche en parcourant la hiérarchie de
/// vues depuis le cadre de thème, en comparant la valeur des champs de texte au
/// titre de la fenêtre.
#[cfg(target_os = "macos")]
unsafe fn title_view(
    window: *mut objc2::runtime::AnyObject,
) -> Option<*mut objc2::runtime::AnyObject> {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    let content: *mut AnyObject = msg_send![window, contentView];
    if content.is_null() {
        return None;
    }
    let theme: *mut AnyObject = msg_send![content, superview];
    if theme.is_null() {
        return None;
    }
    let title: *mut AnyObject = msg_send![window, title];
    if title.is_null() {
        return None;
    }
    let field_class = AnyClass::get(c"NSTextField")? as *const AnyClass;
    find_title_view(theme, title, field_class, 0)
}

/// Parcours récursif de la hiérarchie à la recherche du champ du titre.
#[cfg(target_os = "macos")]
unsafe fn find_title_view(
    node: *mut objc2::runtime::AnyObject,
    title: *mut objc2::runtime::AnyObject,
    field_class: *const objc2::runtime::AnyClass,
    depth: u32,
) -> Option<*mut objc2::runtime::AnyObject> {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    if node.is_null() || depth > 16 {
        return None;
    }
    let is_field: bool = msg_send![node, isKindOfClass: field_class];
    if is_field {
        let value: *mut AnyObject = msg_send![node, stringValue];
        if !value.is_null() {
            let equal: bool = msg_send![value, isEqualToString: title];
            if equal {
                return Some(node);
            }
        }
    }
    let subviews: *mut AnyObject = msg_send![node, subviews];
    if subviews.is_null() {
        return None;
    }
    let count: usize = msg_send![subviews, count];
    for index in 0..count {
        let child: *mut AnyObject = msg_send![subviews, objectAtIndex: index];
        if let Some(found) = find_title_view(child, title, field_class, depth + 1) {
            return Some(found);
        }
    }
    None
}

/// Fond et barre de titre natifs de la fenêtre macOS.
///
/// eframe/winit fournissent les décorations natives, mais la barre de titre
/// dessine sa propre teinte, qui se détache du fond `BASE` (#0a0a0a) de
/// l'application. On la rend donc transparente, on supprime son séparateur et on
/// fait **épouser toute la fenêtre à la vue** : la barre affiche alors exactement
/// les mêmes pixels que le reste de l'interface, sans aucune délimitation.
/// L'apparence est forcée en sombre pour garder titre et « feux tricolores »
/// lisibles. Le fond de fenêtre est réglé sur `BASE` par sécurité.
///
/// Sans effet sur Windows/Linux (cf. `cfg`).
#[cfg(target_os = "macos")]
fn configure_macos_window() {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    // BASE (#0a0a0a) exprimé en composantes sRGB normalisées.
    const BASE_SRGB: f64 = 0x0a as f64 / 255.0;
    // NSWindowStyleMaskFullSizeContentView : la vue couvre aussi la barre de titre.
    const FULL_SIZE_CONTENT_VIEW: usize = 1 << 15;
    // NSTitlebarSeparatorStyleNone : supprime le liseré sous la barre de titre.
    const SEPARATOR_NONE: isize = 1;

    // SAFETY: appels AppKit classiques, exécutés sur le fil principal (boucle
    // d'événements de winit) où la fenêtre existe déjà. Chaque résultat est
    // vérifié avant usage ; en cas d'absence on ne fait rien.
    unsafe {
        let Some(window) = macos_main_window() else {
            return;
        };

        // La vue épouse toute la fenêtre : la barre de titre transparente laisse
        // alors voir les pixels de l'interface, donc une teinte rigoureusement
        // identique au fond.
        let mask: usize = msg_send![window, styleMask];
        let _: () = msg_send![window, setStyleMask: mask | FULL_SIZE_CONTENT_VIEW];
        let _: () = msg_send![window, setTitlebarAppearsTransparent: true];
        let _: () = msg_send![window, setTitlebarSeparatorStyle: SEPARATOR_NONE];

        // Fond de fenêtre = couleur unique de l'application (visible si une zone
        // échappait au rendu, entre autres sous les « feux tricolores »).
        if let Some(color_class) = AnyClass::get(c"NSColor") {
            let color: *mut AnyObject = msg_send![
                color_class,
                colorWithSRGBRed: BASE_SRGB,
                green: BASE_SRGB,
                blue: BASE_SRGB,
                alpha: 1.0_f64
            ];
            if !color.is_null() {
                let _: () = msg_send![window, setBackgroundColor: color];
            }
        }

        // Apparence sombre : texte du titre et « feux tricolores » clairs, même
        // si le thème du système est clair.
        let (Some(appearance_class), Some(string_class)) = (
            AnyClass::get(c"NSAppearance"),
            AnyClass::get(c"NSString"),
        ) else {
            return;
        };
        let name: *mut AnyObject =
            msg_send![string_class, stringWithUTF8String: c"NSAppearanceNameDarkAqua".as_ptr()];
        if name.is_null() {
            return;
        }
        let appearance: *mut AnyObject = msg_send![appearance_class, appearanceNamed: name];
        if !appearance.is_null() {
            let _: () = msg_send![window, setAppearance: appearance];
        }

        // Les « feux tricolores » natifs collent au coin supérieur gauche et le
        // titre reste centré sur la barre : on écarte les uns et on aligne
        // l'autre. La géométrie est réappliquée à chaque image (voir `update`)
        // car AppKit la réinitialise lors des remises en page.
        sync_macos_titlebar();
    }
}

/// Décode l'icône embarquée en RGBA non prémultiplié `(largeur, hauteur, pixels)`.
fn icon_rgba() -> Option<(usize, usize, Vec<u8>)> {
    // Sur macOS, le Dock dessine l'image telle quelle, sans ajouter de marge.
    // Il faut donc une icône déjà « rentrée » dans la zone sûre Apple (le visuel
    // occupe ≈ 82 % du canevas, soit 840/1024, comme les icônes système), sinon
    // elle paraît plus grosse que les autres. On embarque un PNG dédié — au même
    // cadrage que le `.icns` du paquet. Windows et Linux conservent l'icône
    // pleine (`icon.png`) : c'est leur convention.
    #[cfg(target_os = "macos")]
    const PNG: &[u8] = include_bytes!("../assets/icon-macos.png");
    #[cfg(not(target_os = "macos"))]
    const PNG: &[u8] = include_bytes!("../assets/icon.png");
    let mut reader = png::Decoder::new(PNG).read_info().ok()?;
    let mut buffer = vec![0_u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).ok()?;
    let data = &buffer[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .chunks_exact(3)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),
        png::ColorType::Grayscale => data
            .iter()
            .flat_map(|&grey| [grey, grey, grey, 255])
            .collect(),
        _ => return None,
    };
    Some((info.width as usize, info.height as usize, rgba))
}

/// Icône de barre des tâches / en-tête de fenêtre.
fn load_app_icon() -> Option<egui::IconData> {
    let (width, height, rgba) = icon_rgba()?;
    Some(egui::IconData {
        rgba,
        width: width as u32,
        height: height as u32,
    })
}

/// Ajoute une police système contenant les symboles de l'interface (`✔ ▶ ↻`)
/// absents de la police par défaut d'egui — sans elle, ces glyphes s'affichent
/// en carré.
///
/// Aucune police n'est embarquée dans le binaire : celle fournie par le système
/// est lue au démarrage et n'est utilisée qu'en **dernier recours** (repli), donc
/// jamais pour les caractères déjà couverts. En l'absence de police compatible,
/// on ne fait rien (dégradation silencieuse).
///
/// Une seconde police système fournit les glyphes de fenêtre réduire / agrandir
/// / fermer, de sorte que les boutons de la barre de titre soient ceux de la
/// plateforme (voir [`paint_window_glyph`]).
fn install_symbol_font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    // 1. Symboles généraux de l'interface (`✔ ▶ ↻`…), ajoutés **en repli** pour
    //    les caractères que la police d'egui ne couvre pas.
    const SYMBOL_CANDIDATES: &[&str] = &[
        "C:/Windows/Fonts/seguisym.ttf",
        "C:/Windows/Fonts/SEGUISYM.TTF",
    ];
    if let Some(data) = SYMBOL_CANDIDATES.iter().find_map(|path| std::fs::read(path).ok()) {
        fonts
            .font_data
            .insert("trackwee-symbols".to_owned(), egui::FontData::from_owned(data));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("trackwee-symbols".to_owned());
        }
    }

    // 2. Glyphes réduire / agrandir / fermer, tels que les dessine le système
    //    (Segoe Fluent Icons sur Windows 11, Segoe MDL2 Assets sur Windows 10).
    //    Ils sont enregistrés sous une famille dédiée, employée uniquement par
    //    les boutons de la barre de titre : le reste du texte n'est pas touché.
    const ICON_CANDIDATES: &[&str] = &[
        "C:/Windows/Fonts/segoeicons.ttf",
        "C:/Windows/Fonts/SegoeIcons.ttf",
        "C:/Windows/Fonts/segmdl2.ttf",
        "C:/Windows/Fonts/SEGMDL2.TTF",
    ];
    if let Some(data) = ICON_CANDIDATES.iter().find_map(|path| std::fs::read(path).ok()) {
        fonts
            .font_data
            .insert(WINDOW_ICON_FAMILY.to_owned(), egui::FontData::from_owned(data));
        fonts.families.insert(
            egui::FontFamily::Name(WINDOW_ICON_FAMILY.into()),
            vec![WINDOW_ICON_FAMILY.to_owned()],
        );
        WINDOW_ICONS_READY.store(true, Ordering::Relaxed);
    }

    ctx.set_fonts(fonts);
}

/// Applique la palette sombre de la maquette au style egui.
fn configure_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BASE;
    visuals.window_fill = BASE;
    visuals.extreme_bg_color = HIGHLIGHT;
    visuals.faint_bg_color = ELEVATED;
    visuals.override_text_color = Some(WHITE);
    visuals.hyperlink_color = VIOLET_TEXT;
    visuals.selection.bg_fill = VIOLET.gamma_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.0_f32, VIOLET);
    // Aucune bordure nulle part : ni contour de fenêtre, ni trait de séparation
    // des panneaux (egui dessine ce dernier avec `noninteractive.bg_stroke`).
    visuals.window_stroke = Stroke::NONE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.weak_bg_fill = HIGHLIGHT;
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x30, 0x30, 0x30);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(0x38, 0x38, 0x38);
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.rounding = Rounding::same(8.0);
        widget.fg_stroke = Stroke::new(1.0_f32, WHITE);
    }
    style.visuals = visuals;

    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    // Barres de défilement « flottantes » : elles ne réservent aucun espace de
    // mise en page. Indispensable ici, sinon la bande réservée par la barre du
    // panneau latéral s'ajoute à l'écart [`SECTION_GAP`] entre les colonnes et
    // le rend bien plus large que l'écart vertical.
    style.spacing.scroll = egui::style::ScrollStyle::floating();
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.text_styles = [
        (egui::TextStyle::Heading, egui::FontId::new(21.0, egui::FontFamily::Proportional)),
        (egui::TextStyle::Body, egui::FontId::new(14.0, egui::FontFamily::Proportional)),
        (egui::TextStyle::Button, egui::FontId::new(14.0, egui::FontFamily::Proportional)),
        (egui::TextStyle::Small, egui::FontId::new(11.0, egui::FontFamily::Proportional)),
        (egui::TextStyle::Monospace, egui::FontId::new(12.0, egui::FontFamily::Monospace)),
    ]
    .into();

    ctx.set_style(style);
}

// ---------------------------------------------------------------------------
// Aides de dessin
// ---------------------------------------------------------------------------

/// Cadre commun à **toutes** les sections : coins arrondis et **sans bordure**.
/// La séparation d'avec le fond se fait uniquement par la nuance de noir (les
/// sections sont légèrement plus claires que le fond).
fn section_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(ELEVATED)
        .rounding(Rounding::same(12.0))
        .inner_margin(egui::Margin::same(16.0))
}

/// Section arrondie de la barre latérale.
fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    section_frame().show(ui, add).inner
}

/// Fixe l'écart vertical d'un conteneur de sections à [`SECTION_GAP`].
///
/// On passe par `item_spacing` (l'espacement qu'egui insère lui-même entre deux
/// widgets) plutôt que par des marges ajoutées à la main : egui garantit alors
/// un écart **strictement identique** entre toutes les sections qui se suivent,
/// quelle que soit leur nature (cadre, rangée de boutons, bannière…).
fn uniform_section_spacing(ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.y = SECTION_GAP;
}

/// Famille de police interne réservée aux glyphes de fenêtre natifs (voir
/// [`install_symbol_font`]). Elle n'est employée que par les boutons réduire /
/// agrandir / fermer.
const WINDOW_ICON_FAMILY: &str = "trackwee-window-icons";

/// Vrai lorsque les glyphes de fenêtre du système ont pu être chargés au
/// démarrage : les boutons sont alors rendus avec la police native, sinon avec
/// un tracé vectoriel de repli.
static WINDOW_ICONS_READY: AtomicBool = AtomicBool::new(false);

/// Codes des glyphes de fenêtre de la police d'icônes Windows, identiques à
/// ceux de la barre de titre du système.
const GLYPH_MINIMIZE: &str = "\u{E921}";
const GLYPH_MAXIMIZE: &str = "\u{E922}";
const GLYPH_RESTORE: &str = "\u{E923}";
const GLYPH_CLOSE: &str = "\u{E8BB}";

/// Action d'un bouton de la barre de titre personnalisée.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowAction {
    Minimize,
    Maximize,
    Close,
}

/// Bascule entre fenêtre agrandie et taille normale.
fn toggle_maximized(ctx: &egui::Context) {
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
}

/// Dessine le glyphe d'un bouton système (réduire, agrandir, fermer).
///
/// Le tracé est celui de la police d'icônes de la plateforme lorsqu'elle a pu
/// être chargée : les boutons sont alors **identiques à ceux du système**. À
/// défaut (autres systèmes, police absente), un tracé vectoriel équivalent est
/// employé pour que le bouton reste lisible.
fn paint_window_glyph(
    painter: &egui::Painter,
    rect: egui::Rect,
    action: WindowAction,
    color: Color32,
    maximized: bool,
) {
    if WINDOW_ICONS_READY.load(Ordering::Relaxed) {
        let glyph = match action {
            WindowAction::Minimize => GLYPH_MINIMIZE,
            WindowAction::Maximize if maximized => GLYPH_RESTORE,
            WindowAction::Maximize => GLYPH_MAXIMIZE,
            WindowAction::Close => GLYPH_CLOSE,
        };
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            egui::FontId::new(10.0, egui::FontFamily::Name(WINDOW_ICON_FAMILY.into())),
            color,
        );
        return;
    }

    let center = rect.center();
    let half = 5.0;
    let stroke = Stroke::new(1.1_f32, color);
    match action {
        WindowAction::Minimize => {
            painter.line_segment(
                [
                    egui::pos2(center.x - half, center.y + 3.0),
                    egui::pos2(center.x + half, center.y + 3.0),
                ],
                stroke,
            );
        }
        WindowAction::Maximize => {
            let square = egui::Rect::from_center_size(center, egui::vec2(9.0, 9.0));
            painter.rect_stroke(square, 0.0, stroke);
        }
        WindowAction::Close => {
            painter.line_segment(
                [
                    egui::pos2(center.x - half, center.y - half),
                    egui::pos2(center.x + half, center.y + half),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(center.x - half, center.y + half),
                    egui::pos2(center.x + half, center.y - half),
                ],
                stroke,
            );
        }
    }
}

/// Zones invisibles le long des bords de la fenêtre : elles rétablissent le
/// redimensionnement natif, perdu lorsque les décorations sont désactivées.
fn resize_handles(ctx: &egui::Context) {
    // Fenêtre agrandie : aucun bord à étirer.
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }

    let screen = ctx.screen_rect();
    let t = 5.0;
    let zones: [(egui::Rect, egui::ResizeDirection, egui::CursorIcon); 8] = [
        (
            egui::Rect::from_min_max(
                egui::pos2(screen.left() + t, screen.top()),
                egui::pos2(screen.right() - t, screen.top() + t),
            ),
            egui::ResizeDirection::North,
            egui::CursorIcon::ResizeNorth,
        ),
        (
            egui::Rect::from_min_max(
                egui::pos2(screen.left() + t, screen.bottom() - t),
                egui::pos2(screen.right() - t, screen.bottom()),
            ),
            egui::ResizeDirection::South,
            egui::CursorIcon::ResizeSouth,
        ),
        (
            egui::Rect::from_min_max(
                egui::pos2(screen.left(), screen.top() + t),
                egui::pos2(screen.left() + t, screen.bottom() - t),
            ),
            egui::ResizeDirection::West,
            egui::CursorIcon::ResizeWest,
        ),
        (
            egui::Rect::from_min_max(
                egui::pos2(screen.right() - t, screen.top() + t),
                egui::pos2(screen.right(), screen.bottom() - t),
            ),
            egui::ResizeDirection::East,
            egui::CursorIcon::ResizeEast,
        ),
        (
            egui::Rect::from_min_max(screen.min, egui::pos2(screen.left() + t, screen.top() + t)),
            egui::ResizeDirection::NorthWest,
            egui::CursorIcon::ResizeNorthWest,
        ),
        (
            egui::Rect::from_min_max(
                egui::pos2(screen.right() - t, screen.top()),
                egui::pos2(screen.right(), screen.top() + t),
            ),
            egui::ResizeDirection::NorthEast,
            egui::CursorIcon::ResizeNorthEast,
        ),
        (
            egui::Rect::from_min_max(
                egui::pos2(screen.left(), screen.bottom() - t),
                egui::pos2(screen.left() + t, screen.bottom()),
            ),
            egui::ResizeDirection::SouthWest,
            egui::CursorIcon::ResizeSouthWest,
        ),
        (
            egui::Rect::from_min_max(
                egui::pos2(screen.right() - t, screen.bottom() - t),
                screen.max,
            ),
            egui::ResizeDirection::SouthEast,
            egui::CursorIcon::ResizeSouthEast,
        ),
    ];

    for (index, (rect, direction, cursor)) in zones.into_iter().enumerate() {
        egui::Area::new(egui::Id::new(("resize_zone", index)))
            .fixed_pos(rect.min)
            .movable(false)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                let (_, response) = ui.allocate_exact_size(rect.size(), egui::Sense::drag());
                if response.hovered() || response.dragged() {
                    ui.ctx().set_cursor_icon(cursor);
                }
                if response.drag_started() {
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
                }
            });
    }
}

/// Jeu de couleurs d'un bouton.
#[derive(Clone, Copy)]
struct ButtonStyle {
    base: Color32,
    hover: Color32,
    text: Color32,
}

const PRIMARY_BUTTON: ButtonStyle = ButtonStyle {
    base: VIOLET,
    hover: VIOLET_HOVER,
    text: BLACK,
};
const LIGHT_BUTTON: ButtonStyle = ButtonStyle {
    base: WHITE,
    hover: Color32::from_rgb(0xf2, 0xf2, 0xf2),
    text: BLACK,
};
const GHOST_BUTTON: ButtonStyle = ButtonStyle {
    base: HIGHLIGHT,
    hover: Color32::from_rgb(0x2f, 0x2f, 0x2f),
    text: WHITE,
};
/// Style du bouton d'arrêt (teinte d'alerte, calculée à l'exécution).
fn danger_button() -> ButtonStyle {
    ButtonStyle {
        base: RED.gamma_multiply(0.25),
        hover: RED.gamma_multiply(0.4),
        text: RED,
    }
}

/// Bouton en pastille respectant la palette de la maquette.
fn styled_button(
    ui: &mut egui::Ui,
    label: &str,
    style: ButtonStyle,
    enabled: bool,
) -> egui::Response {
    let mut scoped = (**ui.style()).clone();
    let widgets = &mut scoped.visuals.widgets;
    widgets.inactive.weak_bg_fill = style.base;
    widgets.inactive.bg_stroke = Stroke::NONE;
    widgets.inactive.fg_stroke = Stroke::new(1.0_f32, style.text);
    widgets.hovered.weak_bg_fill = style.hover;
    widgets.hovered.bg_stroke = Stroke::NONE;
    widgets.hovered.fg_stroke = Stroke::new(1.0_f32, style.text);
    widgets.active.weak_bg_fill = style.hover;
    widgets.active.bg_stroke = Stroke::NONE;
    widgets.active.fg_stroke = Stroke::new(1.0_f32, style.text);
    widgets.noninteractive.weak_bg_fill = style.base.gamma_multiply(0.35);
    widgets.noninteractive.bg_stroke = Stroke::NONE;
    widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, MUTED);
    scoped.spacing.button_padding = egui::vec2(14.0, 7.0);

    let text = RichText::new(label).color(style.text).size(13.0).strong();
    ui.scope(|ui| {
        ui.set_style(scoped);
        ui.add_enabled(
            enabled,
            egui::Button::new(text).rounding(Rounding::same(20.0)),
        )
    })
    .inner
}

/// Pastille de texte colorée.
fn badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::none()
        .fill(color.gamma_multiply(0.16))
        .rounding(Rounding::same(10.0))
        .inner_margin(egui::Margin::symmetric(9.0, 3.0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).strong().color(color));
        });
}

/// En-tête de colonne du tableau.
fn header_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(10.0).color(MUTED));
}

/// Dernière colonne du tableau : elle absorbe toute la largeur encore libre.
///
/// Sans elle, la grille s'arrête à la fin de la colonne « FICHIER » et le
/// tableau (zébrage compris) n'atteint pas le bord droit de la section. Comme
/// egui donne à la dernière colonne la largeur restante avant le bord, cette
/// cellule vide étire toujours la ligne jusqu'au bord, miniatures chargées ou
/// non, et se réduit à zéro si le contenu occupe déjà toute la place.
fn elastic_column(ui: &mut egui::Ui) {
    let remaining = ui.available_width().max(0.0);
    let _ = ui.allocate_space(egui::vec2(remaining, 0.0));
}

/// Cellule de statut : animation pendant le travail, pastille sinon.
///
/// Un fichier « Local / Hors sync » (ajout manuel) porte un tag dédié et n'entre
/// jamais dans le miroir de synchronisation. Un fichier apparié par ses tags
/// internes (mp3 renommé) est signalé par un repère « Renommé ».
fn status_cell(ui: &mut egui::Ui, row: &TrackRow) {
    ui.horizontal(|ui| {
        if row.local_untracked {
            badge(ui, tr("Local / Hors sync"), AMBER);
            return;
        }
        if row.stage.is_active() {
            ui.add(egui::Spinner::new().size(12.0).color(row.stage.color()));
        }
        badge(ui, row.stage.label(), row.stage.color());
        if row.matched_by_tag {
            badge(ui, tr("Renommé"), SKY);
        }
    });
}

/// Miniature **cliquable** de la vidéo source d'une piste.
///
/// Un clic ouvre le lien YouTube correspondant. L'espace (64×36) est **toujours**
/// réservé, même sans miniature : la colonne garde donc une largeur fixe et son
/// apparition ne décale aucune colonne voisine. Renvoie une demande de
/// chargement tant que l'image n'est pas en cache.
fn thumbnail_cell(
    ui: &mut egui::Ui,
    row: &TrackRow,
    thumbnails: &HashMap<String, egui::TextureHandle>,
) -> Option<ThumbnailRequest> {
    let size = egui::vec2(64.0, 36.0);
    // Sans lien exploitable, on réserve tout de même la place de la colonne.
    let Some(url) = row.source_url.as_deref() else {
        ui.allocate_exact_size(size, egui::Sense::hover());
        return None;
    };
    let Some(id) = youtube_video_id(url) else {
        ui.allocate_exact_size(size, egui::Sense::hover());
        return None;
    };
    match thumbnails.get(&id) {
        Some(texture) => {
            let response = ui
                .add(
                    egui::Image::new(egui::load::SizedTexture::new(texture.id(), size))
                        .sense(egui::Sense::click()),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tr("Ouvrir la vidéo source"));
            if response.clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url.to_owned()));
            }
            None
        }
        None => {
            // Réserve la place de la miniature, cliquable dès maintenant, et
            // demande son chargement en tâche de fond.
            let (_rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
            let response = response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(tr("Ouvrir la vidéo source"));
            if response.clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url.to_owned()));
            }
            let thumbnail = thumbnail_url(&id);
            Some(ThumbnailRequest {
                id,
                url: thumbnail,
            })
        }
    }
}

/// Extrait l'identifiant de vidéo YouTube d'un lien (`…watch?v=ID`).
fn youtube_video_id(url: &str) -> Option<String> {
    trackwee::youtube::video_id_from_url(url)
}

/// URL de la miniature d'une vidéo YouTube.
fn thumbnail_url(video_id: &str) -> String {
    format!("https://i.ytimg.com/vi/{video_id}/mqdefault.jpg")
}

/// Décode les octets d'une miniature (JPEG) en pixels RGBA prêts pour une texture.
fn decode_thumbnail(bytes: &[u8]) -> Option<([usize; 2], Vec<u8>)> {
    let decoded = image::load_from_memory(bytes).ok()?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(([width as usize, height as usize], rgba.into_raw()))
}

/// Cellule d'actions d'une piste : écouter, valider, re-télécharger.
///
/// Les actions sont poussées dans `actions` (appliquées après le rendu) car
/// l'itération du tableau emprunte déjà la liste des lignes.
fn row_actions(
    ui: &mut egui::Ui,
    row: &TrackRow,
    index: usize,
    running: bool,
    actions: &mut Vec<RowAction>,
) {
    ui.horizontal(|ui| {
        if row.busy {
            ui.add(egui::Spinner::new().size(12.0).color(SKY));
            ui.label(RichText::new(tr("Remplacement…")).size(11.0).color(SKY));
            return;
        }
        if row.has_file() {
            if styled_button(ui, tr("▶ Écouter"), GHOST_BUTTON, true).clicked() {
                if let Some(path) = &row.output_path {
                    actions.push(RowAction::Open(path.clone()));
                }
            }
            // Un ajout manuel (« Local / Hors sync ») n'appartient pas à la
            // synchronisation : aucun remplacement n'est proposé.
            if !row.local_untracked
                && styled_button(ui, tr("↻ Remplacer"), GHOST_BUTTON, !running).clicked()
            {
                actions.push(RowAction::Redownload(index));
            }
        } else if row.stage == TrackStage::Failed {
            if styled_button(ui, tr("↻ Réessayer"), GHOST_BUTTON, !running).clicked() {
                actions.push(RowAction::Redownload(index));
            }
        } else {
            ui.label(RichText::new("—").size(11.0).color(MUTED));
        }
    });
}

/// Vignette d'album dégradée avec une note de musique.
///
/// La note est dessinée au trait plutôt que rendue par une police : cela évite
/// tout glyphe manquant (carré) selon les polices disponibles.
fn album_tile(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(56.0, 56.0), egui::Sense::hover());
    let painter = ui.painter().clone();
    painter.rect_filled(rect, Rounding::same(8.0), VIOLET.gamma_multiply(0.20));
    let center = rect.center();
    let head = egui::pos2(center.x - 4.0, center.y + 7.0);
    painter.circle_filled(head, 4.5, VIOLET_TEXT);
    let stroke = Stroke::new(2.2_f32, VIOLET_TEXT);
    painter.line_segment(
        [
            egui::pos2(head.x + 4.5, head.y),
            egui::pos2(head.x + 4.5, center.y - 10.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(head.x + 4.5, center.y - 10.0),
            egui::pos2(head.x + 12.0, center.y - 4.0),
        ],
        stroke,
    );
}

/// Icône de dépôt de fichier (flèche vers le bas + ondes).
fn upload_icon(ui: &mut egui::Ui, hovered: bool) {
    let color = if hovered { VIOLET_HOVER } else { VIOLET };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(46.0, 46.0), egui::Sense::hover());
    let painter = ui.painter().clone();
    let center = rect.center();
    let stroke = Stroke::new(2.5_f32, color);
    painter.line_segment(
        [
            egui::pos2(center.x, center.y - 18.0),
            egui::pos2(center.x, center.y + 2.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(center.x, center.y + 2.0),
            egui::pos2(center.x - 8.0, center.y - 6.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(center.x, center.y + 2.0),
            egui::pos2(center.x + 8.0, center.y - 6.0),
        ],
        stroke,
    );
    for (radius, width) in [(16.0_f32, 1.5_f32), (11.0_f32, 1.5_f32)] {
        painter.add(egui::Shape::line(
            (0..=24)
                .map(|step| {
                    let t = step as f32 / 24.0;
                    let angle = std::f32::consts::PI * (0.25 + 0.5 * t);
                    egui::pos2(
                        center.x - radius * angle.cos(),
                        center.y + 8.0 + radius * angle.sin() * 0.55,
                    )
                })
                .collect(),
            Stroke::new(width, color.gamma_multiply(0.7)),
        ));
    }
}

// ---------------------------------------------------------------------------
// Utilitaires
// ---------------------------------------------------------------------------

fn is_csv(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"))
}

fn format_duration(ms: Option<u64>) -> String {
    match ms {
        Some(ms) => {
            let seconds = ms / 1000;
            format!("{}:{:02}", seconds / 60, seconds % 60)
        }
        None => "—".to_string(),
    }
}

fn format_total_duration(ms: u64) -> String {
    let minutes = ms / 60_000;
    if minutes >= 60 {
        format!("{} h {:02}", minutes / 60, minutes % 60)
    } else {
        format!("{minutes} min")
    }
}

/// Lit le fichier `version.txt` de la branche `main` et renvoie la dernière
/// version publiée (ex. « 1.4 », sans le préfixe « v » éventuel).
///
/// Toute erreur — hors ligne, fichier absent, réponse inattendue — est avalée :
/// le contrôle de version ne doit jamais gêner l'application.
async fn fetch_latest_version() -> Option<String> {
    let client = spotify_oauth::http_client().ok()?;
    let response = client.get(VERSION_URL).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let text = response.text().await.ok()?;
    let version = text.lines().next()?.trim().trim_start_matches('v').trim();
    if version.is_empty() {
        None
    } else {
        Some(version.to_string())
    }
}

/// Vrai si `candidate` est une version strictement plus récente que `current`.
///
/// La comparaison porte sur « majeur.mineur » : le correctif éventuel d'un tag
/// est ignoré, comme dans l'affichage de la version de l'application.
fn is_newer_version(candidate: &str, current: &str) -> bool {
    fn parse(value: &str) -> (u64, u64) {
        let value = value.trim().trim_start_matches('v');
        let mut parts = value.split('.');
        let major = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
        let minor = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
        (major, minor)
    }
    parse(candidate) > parse(current)
}

fn open_url(url: &str) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

fn open_in_file_manager(path: &str) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

/// Ouvre un fichier avec l'application système par défaut (lecture audio).
fn open_path(path: &str) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", path])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

/// Dossier de sortie par défaut : le Bureau de l'utilisateur.
///
/// La playlist y est ensuite placée dans un sous-dossier portant son nom.
fn default_output_dir() -> PathBuf {
    UserDirs::new()
        .and_then(|dirs| dirs.desktop_dir().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("out"))
}

/// Playlist de démonstration (mêmes pistes que la maquette HTML).
fn demo_playlist() -> Playlist {
    let entries: [(&str, &str, &str, u64); 8] = [
        ("Midnight City", "M83", "Hurry Up, We're Dreaming", 4 * 60 + 3),
        ("Nightcall", "Kavinsky", "OutRun", 4 * 60 + 18),
        (
            "Instant Crush (feat. Julian Casablancas)",
            "Daft Punk",
            "Random Access Memories",
            5 * 60 + 37,
        ),
        ("Resonance", "HOME", "Odyssey", 3 * 60 + 32),
        (
            "The Less I Know The Better",
            "Tame Impala",
            "Currents",
            3 * 60 + 36,
        ),
        ("Sunset", "The Midnight", "Endless Summer", 4 * 60 + 22),
        ("Intro", "The xx", "xx", 2 * 60 + 8),
        ("Veridis Quo", "Daft Punk", "Discovery", 5 * 60 + 45),
    ];

    let tracks = entries
        .iter()
        .enumerate()
        .map(|(index, (title, artist, album, seconds))| {
            trackwee::models::Track {
                position: index as u32 + 1,
                title: (*title).to_string(),
                artists: vec![(*artist).to_string()],
                album: Some((*album).to_string()),
                duration_ms: Some(seconds * 1000),
                ..Default::default()
            }
        })
        .collect::<Vec<_>>();

    Playlist {
        id: "demo".to_string(),
        name: "Night Drive • Sélection 2026".to_string(),
        declared_track_count: Some(tracks.len() as u32),
        tracks,
        ..Default::default()
    }
}
