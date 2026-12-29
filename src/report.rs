use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::models::Playlist;

/// Statut final d'une piste dans le rapport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackStatus {
    /// Source officielle (YouTube Music) récupérée, taggée et écrite.
    Success,
    /// Fichier écrit mais source non officielle (clip, live, reprise…).
    Uncertain,
    /// Aucune source exploitable, ou échec de récupération/taggage.
    Failed,
}

/// Code machine expliquant un statut non nominal.
///
/// Volontairement sans texte : la couche de présentation choisit la formulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureReason {
    /// Aucun provider n'a renvoyé de candidat.
    NoSource,
    /// Un candidat existe mais son score est inférieur au seuil.
    BelowThreshold,
    /// Le provider a échoué pendant la récupération du fichier.
    FetchFailed,
    /// L'écriture des tags a échoué.
    TaggingFailed,
    /// Aucune source n'atteint le débit minimal exigé (MP3 320 kbit/s).
    LowBitrate,
    /// Le conteneur renvoyé ne correspond pas au format demandé.
    UnsupportedFormat,
    /// Opération interrompue par l'utilisateur.
    Cancelled,
    /// Le provider est indisponible (dossier absent, binaire manquant…).
    ProviderUnavailable,
}

/// Résultat détaillé pour une piste.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackReport {
    pub position: u32,
    pub title: String,
    pub artists: Vec<String>,
    pub status: TrackStatus,
    /// `true` si la source retenue est un clip / une vidéo musicale (le titre ou
    /// la description contient un marqueur de clip). Signale une version à
    /// remplacer par un enregistrement purement audio.
    #[serde(default)]
    pub is_clip: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(rename = "match_score", skip_serializing_if = "Option::is_none")]
    pub match_score: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_path: Option<String>,
    /// Lien vers la source téléchargée (vidéo YouTube dont provient le son).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<FailureReason>,
    /// Diagnostic technique (code de sortie, erreur système) — jamais localisé.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

impl TrackReport {
    pub fn failed(position: u32, title: &str, artists: &[String], reason: FailureReason) -> Self {
        Self {
            position,
            title: title.to_string(),
            artists: artists.to_vec(),
            status: TrackStatus::Failed,
            is_clip: false,
            provider: None,
            match_score: None,
            output_path: None,
            source_url: None,
            reason: Some(reason),
            diagnostic: None,
        }
    }
}

/// Compteurs agrégés du rapport.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportSummary {
    pub total: usize,
    pub success: usize,
    pub uncertain: usize,
    /// Pistes récupérées mais dont la source est un clip (à remplacer).
    pub clips: usize,
    pub failed: usize,
}

impl ReportSummary {
    fn from_tracks(tracks: &[TrackReport]) -> Self {
        let mut summary = ReportSummary {
            total: tracks.len(),
            ..Default::default()
        };
        for track in tracks {
            match track.status {
                TrackStatus::Success => summary.success += 1,
                TrackStatus::Uncertain => summary.uncertain += 1,
                TrackStatus::Failed => summary.failed += 1,
            }
            if track.is_clip {
                summary.clips += 1;
            }
        }
        summary
    }
}

/// Rapport d'exécution, sérialisé à la racine du dossier de sortie sous
/// `report_<playlist>_<date>_<qualité>.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub generated_at: String,
    pub playlist_id: String,
    pub playlist_name: String,
    pub output_dir: String,
    pub tracks: Vec<TrackReport>,
    pub summary: ReportSummary,
}

impl Report {
    /// Construit un rapport vide, la date étant fixée à l'appel de [`Report::finalize`].
    pub fn new(playlist: &Playlist, output_dir: &Path) -> Self {
        Self {
            generated_at: String::new(),
            playlist_id: playlist.id.clone(),
            playlist_name: playlist.name.clone(),
            output_dir: output_dir.to_string_lossy().to_string(),
            tracks: Vec::new(),
            summary: ReportSummary::default(),
        }
    }

    /// Trie par position et calcule les compteurs + l'horodatage.
    pub fn finalize(mut self) -> Self {
        self.tracks.sort_by_key(|track| track.position);
        self.summary = ReportSummary::from_tracks(&self.tracks);
        self.generated_at = chrono::Local::now()
            .format("%Y-%m-%dT%H:%M:%S%:z")
            .to_string();
        self
    }

    /// Lit le rapport le plus récent (`.report_*.json`) présent dans `dir`.
    ///
    /// Le nom du fichier étant horodaté à la date d'export, on retient le plus
    /// récemment modifié. Les anciens rapports visibles (`report_*.json`) restent
    /// acceptés. `None` si le dossier est absent ou ne contient aucun rapport.
    pub fn load_latest(dir: &Path) -> Option<Report> {
        let mut newest: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
        for entry in std::fs::read_dir(dir).ok()?.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let is_report = (name.starts_with("report_") || name.starts_with(".report_"))
                && name.ends_with(".json");
            if !is_report {
                continue;
            }
            let modified = entry
                .metadata()
                .ok()
                .and_then(|meta| meta.modified().ok())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            if newest.as_ref().map_or(true, |(best, _)| modified > *best) {
                newest = Some((modified, entry.path()));
            }
        }
        let (_, path) = newest?;
        let raw = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    /// Écrit le rapport (écrasement systématique : c'est un artefact d'exécution).
    ///
    /// Le fichier porte un nom commençant par un point (`.report_*.json`) pour
    /// rester discret ; sur Windows, l'attribut « caché » est posé en plus.
    pub fn write_json(&self, path: &Path) -> Result<()> {
        let json = self.to_json()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
        }
        std::fs::write(path, json).map_err(|e| Error::io(path, e))?;
        hide_file(path);
        Ok(())
    }
}

/// Marque le fichier comme caché sur les plateformes où le préfixe `.` ne suffit
/// pas.
///
/// Sur macOS et Linux, un nom commençant par un point est masqué par le Finder
/// et les gestionnaires de fichiers : rien à faire. Windows ignore cette
/// convention et exige l'attribut explicite `FILE_ATTRIBUTE_HIDDEN`.
fn hide_file(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileAttributesW, SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN,
            INVALID_FILE_ATTRIBUTES,
        };
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let current = GetFileAttributesW(wide.as_ptr());
            let attributes = if current == INVALID_FILE_ATTRIBUTES {
                FILE_ATTRIBUTE_HIDDEN
            } else {
                current | FILE_ATTRIBUTE_HIDDEN
            };
            SetFileAttributesW(wide.as_ptr(), attributes);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Playlist;

    fn sample(playlist_name: &str, title: &str) -> Report {
        let playlist = Playlist {
            name: playlist_name.to_string(),
            ..Default::default()
        };
        let mut report = Report::new(&playlist, Path::new("/tmp"));
        report.tracks.push(TrackReport {
            position: 1,
            title: title.to_string(),
            artists: vec!["Artiste".to_string()],
            status: TrackStatus::Success,
            is_clip: false,
            provider: None,
            match_score: None,
            output_path: Some("/tmp/a.mp3".to_string()),
            source_url: None,
            reason: None,
            diagnostic: None,
        });
        report.finalize()
    }

    #[test]
    fn load_latest_reads_the_only_report() {
        let dir = std::env::temp_dir().join(format!("trackwee_report_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".report_Demo_2000-01-01_MP3.json");
        sample("Demo", "Titre").write_json(&path).unwrap();

        let loaded = Report::load_latest(&dir).expect("un rapport doit être lu");
        assert_eq!(loaded.playlist_name, "Demo");
        assert_eq!(loaded.tracks[0].title, "Titre");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_latest_also_reads_legacy_visible_reports() {
        let dir = std::env::temp_dir().join(format!("trackwee_report_legacy_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Ancien nom visible : les rapports déjà sur disque restent lisibles.
        let path = dir.join("report_Demo_2000-01-01_MP3.json");
        sample("Demo", "Titre").write_json(&path).unwrap();

        assert!(Report::load_latest(&dir).is_some());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_latest_returns_none_without_report() {
        let dir = std::env::temp_dir().join(format!("trackwee_report_empty_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Un JSON qui n'est pas un rapport doit être ignoré.
        std::fs::write(dir.join("autre.json"), "{}").unwrap();
        assert!(Report::load_latest(&dir).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
