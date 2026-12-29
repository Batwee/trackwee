//! Registre de synchronisation des playlists, indexé par `playlist_id`.
//!
//! Ce registre vit dans le dossier de configuration natif de l'application
//! (`sync_ledger.json`), à côté de `settings.json`. Il mémorise, pour chaque
//! playlist :
//!
//! - le **dossier réel** utilisé (`root_path`) : si l'utilisateur renomme le
//!   dossier, on le retrouve par ce chemin plutôt qu'en le recréant ;
//! - l'**horodatage** du dernier passage (`last_synced_at`) ;
//! - une **signature** du contenu (noms de fichiers + tailles) qui permet de
//!   reconnaître un dossier déplacé ou renommé sans re-télécharger ;
//! - l'**inventaire des pistes** (nom de fichier, taille, lien YouTube, chemin
//!   et état de la miniature).
//!
//! Aucune chaîne destinée à l'affichage : la localisation reste dans `ui.rs`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Version courante du schéma du registre.
const LEDGER_VERSION: u32 = 1;

/// État d'une miniature (vignette YouTube) pour une piste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThumbStatus {
    /// Aucune vignette attendue (pas de lien YouTube connu).
    #[default]
    NotApplicable,
    /// Vignette présente dans le cache disque de la playlist.
    Ok,
    /// Vignette attendue mais absente (à réparer).
    Missing,
}

/// Piste mémorisée : identité + empreinte légère pour la reconnaître.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LedgerTrack {
    pub title: String,
    #[serde(default)]
    pub artists: Vec<String>,
    /// Nom du fichier local, relatif au dossier de la playlist.
    pub file_name: String,
    /// Taille du fichier en octets (reconnaissance rapide, sans hachage complet).
    #[serde(default)]
    pub size: u64,
    /// Lien de la source téléchargée (vidéo YouTube).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// Chemin relatif de la vignette dans le cache (`.thumbnails/<id>.jpg`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb_path: Option<String>,
    #[serde(default)]
    pub thumb_status: ThumbStatus,
}

/// Entrée d'une playlist dans le registre.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlaylistLedger {
    pub playlist_id: String,
    pub name: String,
    /// Dossier réellement utilisé (peut différer du nom courant si renommé).
    pub root_path: String,
    /// Horodatage Unix (secondes) du dernier passage de synchronisation.
    #[serde(default)]
    pub last_synced_at: u64,
    /// Signature du contenu : reconnaît un dossier déplacé ou renommé.
    #[serde(default)]
    pub signature: String,
    #[serde(default)]
    pub tracks: Vec<LedgerTrack>,
}

impl PlaylistLedger {
    /// Signature du contenu d'après l'inventaire mémorisé.
    pub fn signature(&self) -> String {
        content_signature(self.tracks.iter().map(|track| (track.file_name.clone(), track.size)))
    }
}

/// Registre complet, sérialisé dans `sync_ledger.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncLedger {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub playlists: BTreeMap<String, PlaylistLedger>,
}

fn default_version() -> u32 {
    LEDGER_VERSION
}

impl Default for SyncLedger {
    fn default() -> Self {
        Self {
            version: LEDGER_VERSION,
            playlists: BTreeMap::new(),
        }
    }
}

impl SyncLedger {
    /// `…/config/sync_ledger.json` dans l'emplacement natif de la plateforme.
    pub fn path() -> Option<PathBuf> {
        directories::ProjectDirs::from("io", "batwee", "trackwee")
            .map(|dirs| dirs.config_dir().join("sync_ledger.json"))
    }

    /// Charge le registre ; registre vide si le fichier est absent ou illisible.
    pub fn load() -> Self {
        Self::path()
            .map(|path| Self::load_at(&path))
            .unwrap_or_default()
    }

    /// Lecture « au mieux » depuis un chemin explicite (utile aux tests).
    pub fn load_at(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    /// Enregistre le registre (écriture « au mieux », jamais bloquante).
    pub fn save(&self) {
        if let Some(path) = Self::path() {
            self.save_at(&path);
        }
    }

    /// Écriture « au mieux » vers un chemin explicite.
    pub fn save_at(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                return;
            }
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    /// Entrée d'une playlist, si elle est déjà connue.
    pub fn entry(&self, playlist_id: &str) -> Option<&PlaylistLedger> {
        self.playlists.get(playlist_id)
    }

    /// Insère ou remplace l'entrée d'une playlist.
    pub fn upsert(&mut self, entry: PlaylistLedger) {
        self.version = self.version.max(LEDGER_VERSION);
        self.playlists.insert(entry.playlist_id.clone(), entry);
    }
}

/// Signature stable d'un ensemble de fichiers (nom + taille), indépendante de
/// l'ordre et du chemin racine : deux dossiers au même contenu produisent la
/// même signature, ce qui permet de réassocier un dossier renommé ou déplacé.
pub fn content_signature<I>(files: I) -> String
where
    I: IntoIterator<Item = (String, u64)>,
{
    let mut pairs: Vec<(String, u64)> = files.into_iter().collect();
    pairs.sort();
    let mut material = String::new();
    for (name, size) in &pairs {
        material.push_str(name);
        material.push('\u{1f}');
        material.push_str(&size.to_string());
        material.push('\u{1e}');
    }
    let digest = ring::digest::digest(&ring::digest::SHA256, material.as_bytes());
    digest
        .as_ref()
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, files: &[(&str, u64)]) -> PlaylistLedger {
        PlaylistLedger {
            playlist_id: id.to_string(),
            name: "Demo".to_string(),
            root_path: "/tmp/Demo".to_string(),
            last_synced_at: 1_700_000_000,
            tracks: files
                .iter()
                .map(|(name, size)| LedgerTrack {
                    file_name: name.to_string(),
                    size: *size,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn signature_is_order_independent() {
        let a = content_signature([
            ("a.mp3".to_string(), 10),
            ("b.mp3".to_string(), 20),
        ]);
        let b = content_signature([
            ("b.mp3".to_string(), 20),
            ("a.mp3".to_string(), 10),
        ]);
        assert_eq!(a, b);
    }

    #[test]
    fn signature_changes_with_content() {
        let a = content_signature([("a.mp3".to_string(), 10)]);
        let b = content_signature([("a.mp3".to_string(), 11)]);
        assert_ne!(a, b);
    }

    #[test]
    fn entry_signature_matches_helper() {
        let e = entry("p1", &[("x.mp3", 5), ("y.mp3", 7)]);
        assert_eq!(
            e.signature(),
            content_signature([("x.mp3".to_string(), 5), ("y.mp3".to_string(), 7)])
        );
    }

    #[test]
    fn upsert_replaces_and_round_trips() {
        let mut ledger = SyncLedger::default();
        ledger.upsert(entry("p1", &[("x.mp3", 5)]));
        ledger.upsert(entry("p1", &[("x.mp3", 9)]));
        assert_eq!(ledger.playlists.len(), 1);
        assert_eq!(ledger.entry("p1").unwrap().tracks[0].size, 9);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sync_ledger.json");
        ledger.save_at(&path);
        let reloaded = SyncLedger::load_at(&path);
        assert_eq!(reloaded.entry("p1").unwrap().tracks[0].size, 9);
    }

    #[test]
    fn missing_file_yields_empty_ledger() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = SyncLedger::load_at(&dir.path().join("absent.json"));
        assert!(ledger.playlists.is_empty());
    }
}
