//! Marqueurs Serato (« Serato Markers2 ») : écriture d'un hot cue unique sur le
//! **premier beat** détecté, dans les tags ID3v2 d'un fichier MP3.
//!
//! La chaîne d'outils s'appuie sur des bibliothèques dédiées plutôt que sur une
//! implémentation maison :
//!
//! - **décodage audio** : `symphonia`, via la feature `decode` de `beat-this` ;
//! - **détection de beat** : `beat-this` (réseau de neurones « Beat This! »,
//!   ISMIR 2024, Johannes Kepler Universität Linz ; backend `rten` pur Rust) ;
//! - **structures Serato** : `triseratops` (parser/sérialiseur `Serato Markers2`
//!   de Jan Holthuis, auteur de Mixxx) ;
//! - **conteneur ID3v2** : `lofty` (trame `GEOB`).
//!
//! Sécurité : une sauvegarde `path.bak` est créée avant toute réécriture, puis le
//! tag écrit est relu (aller-retour) pour confirmer la position du hot cue.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use beat_this::{BeatThis, Model, RtenRuntime};
use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::AudioFile;
use lofty::id3::v2::{BinaryFrame, Frame, FrameId, GeneralEncapsulatedObject, Id3v2Tag};
use lofty::mpeg::MpegFile;
use lofty::TextEncoding;
use triseratops::tag::color::Color;
use triseratops::tag::format::id3::ID3Tag;
use triseratops::tag::generic::{Cue, Position, Version};
use triseratops::tag::markers2::{Marker, Markers2, Markers2Content};

use crate::error::{Error, Result};

/// Type MIME porté par la trame `GEOB`.
const MARKERS2_MIME: &str = "application/octet-stream";
/// Taille minimale allouée par Serato pour ce tag (réduit la fragmentation).
const MARKERS2_MIN_SIZE: usize = 470;
/// Version du format `Serato Markers2` écrite par Serato (octets `0x01 0x01`).
const SERATO_VERSION: Version = Version { major: 1, minor: 1 };
/// Couleur du premier hot cue (rouge), au format « stocké » Serato.
const HOT_CUE_COLOR: Color = Color {
    red: 0xCC,
    green: 0x00,
    blue: 0x00,
};

/// Modèle ONNX du spectrogramme log-mel (front-end), fourni par `beat-this`.
const MEL_MODEL_FILE: &str = "mel_spectrogram.onnx";
/// Modèle ONNX de détection de beats (modèle « small », embarqué au dépôt).
const BEAT_MODEL_FILE: &str = "beat_this_small.onnx";

/// Bilan d'une passe de marquage sur une liste de fichiers.
#[derive(Debug, Clone, Copy, Default)]
pub struct MarkerOutcome {
    /// Fichiers marqués avec succès.
    pub written: usize,
    /// Fichiers pour lesquels le marquage a échoué.
    pub failed: usize,
}

/// Marque chaque fichier de `paths` avec un hot cue sur son premier beat.
///
/// Les modèles ONNX ne sont chargés qu'une seule fois puis réutilisés pour toute
/// la liste. Une erreur fatale (modèles absents ou illisibles) interrompt la
/// passe ; les échecs par fichier sont seulement comptés.
///
/// `on_progress` est appelé après chaque fichier traité avec `(traités, total)`
/// afin que l'interface affiche l'avancement du placement des marqueurs.
pub fn write_first_hot_cues(
    paths: &[PathBuf],
    mut on_progress: impl FnMut(usize, usize),
) -> Result<MarkerOutcome> {
    if paths.is_empty() {
        return Ok(MarkerOutcome::default());
    }

    let models = ModelsPaths::locate()?;
    let mut analyzer = BeatThis::new(&RtenRuntime, &models.mel, &models.beat)
        .map_err(|error| Error::marker(error.to_string()))?;

    let total = paths.len();
    let mut outcome = MarkerOutcome::default();
    for (index, path) in paths.iter().enumerate() {
        if mark_one(&mut analyzer, path).is_ok() {
            outcome.written += 1;
        } else {
            outcome.failed += 1;
        }
        on_progress(index + 1, total);
    }
    Ok(outcome)
}

/// Position (ms) du hot cue n°0 déjà présent dans le fichier, s'il existe.
///
/// L'état « déjà marqué » est lu **dans le mp3 lui-même** (tag `Serato
/// Markers2`) : il ne dépend d'aucun fichier annexe, donc il survit à la
/// suppression du rapport d'exécution. `None` si le fichier n'expose aucun tag
/// Serato exploitable, ne contient pas de hot cue, ou n'est pas lisible.
pub fn hot_cue_position(path: &Path) -> Option<u32> {
    let geob = read_markers2_geob(path).ok()??;
    let payload = geob_payload(&geob)?;
    let parsed = Markers2::parse_id3(payload).ok()?;
    let cue = parsed.cues().find(|cue| cue.index == 0)?;
    Some(cue.position.millis)
}

/// Emplacements des deux modèles ONNX nécessaires à `beat-this`.
struct ModelsPaths {
    mel: PathBuf,
    beat: PathBuf,
}

impl ModelsPaths {
    /// Recherche les modèles dans les emplacements usuels.
    ///
    /// Ordre de recherche : à côté de l'exécutable (`models/`, puis
    /// `../Resources/models` dans un bundle macOS), puis dans le répertoire
    /// courant (`models/`, `assets/models`) pour l'exécution depuis les sources.
    fn locate() -> Result<Self> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(base) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf))
        {
            dirs.push(base.join("models"));
            dirs.push(base.join("assets/models"));
            dirs.push(base.join("../Resources/models"));
        }
        if let Ok(cwd) = std::env::current_dir() {
            dirs.push(cwd.join("models"));
            dirs.push(cwd.join("assets/models"));
        }

        let found = dirs.into_iter().find(|dir| {
            dir.join(MEL_MODEL_FILE).is_file() && dir.join(BEAT_MODEL_FILE).is_file()
        });
        match found {
            Some(dir) => Ok(ModelsPaths {
                mel: dir.join(MEL_MODEL_FILE),
                beat: dir.join(BEAT_MODEL_FILE),
            }),
            None => Err(Error::marker(
                "modèles de détection de beats introuvables (mel_spectrogram.onnx / beat_this_small.onnx)"
                    .to_string(),
            )),
        }
    }
}

/// Marque un fichier unique : analyse, sauvegarde, écriture puis vérification.
fn mark_one<M: Model>(analyzer: &mut BeatThis<M>, path: &Path) -> Result<u32> {
    let container = crate::tagger::container_from_path(path);
    if container.as_deref() != Some("mp3") {
        return Err(Error::UnsupportedMarkerFormat(container.unwrap_or_default()));
    }

    let position_ms = first_beat_ms(analyzer, path)?;
    backup(path)?;
    write_markers2(path, position_ms)?;
    verify_markers2(path, position_ms)?;
    Ok(position_ms)
}

/// Position du premier beat détecté par `beat-this`, en millisecondes.
///
/// En l'absence de beat détectable (silence intégral, fichier vide), la position
/// 0 est retenue.
fn first_beat_ms<M: Model>(analyzer: &mut BeatThis<M>, path: &Path) -> Result<u32> {
    let analysis = analyzer
        .analyze_file(path)
        .map_err(|error| Error::marker(error.to_string()))?;
    let seconds = analysis.beats.first().copied().unwrap_or(0.0).max(0.0);
    Ok((seconds * 1000.0).round() as u32)
}

/// Copie `path` en `path.bak` si la sauvegarde n'existe pas encore.
///
/// Ne jamais écraser une sauvegarde existante : `path.bak` doit rester la
/// version d'origine du fichier, même après plusieurs passes de marquage.
fn backup(path: &Path) -> Result<()> {
    let mut name = path.as_os_str().to_os_string();
    name.push(".bak");
    let target = PathBuf::from(name);
    if target.exists() {
        return Ok(());
    }
    std::fs::copy(path, &target).map_err(|error| Error::io(&target, error))?;
    Ok(())
}

/// Écrit (ou remplace) le tag « Serato Markers2 » avec un unique hot cue.
fn write_markers2(path: &Path, position_ms: u32) -> Result<()> {
    let mut mpeg = {
        let mut file = std::fs::File::open(path).map_err(|error| Error::io(path, error))?;
        MpegFile::read_from(&mut file, ParseOptions::new())?
    };

    if mpeg.id3v2().is_none() {
        mpeg.set_id3v2(Id3v2Tag::new());
    }
    let tag = mpeg.id3v2_mut().expect("un tag ID3v2 vient d'être créé");

    // Retire un éventuel marqueur Serato précédent pour éviter les doublons.
    tag.retain(|frame| !is_serato_markers2(frame));

    let payload = GeneralEncapsulatedObject::new(
        TextEncoding::Latin1,
        Some(MARKERS2_MIME.to_string()),
        None,
        Some(serato_descriptor().to_string()),
        markers2_payload(position_ms),
    )
    .as_bytes();

    tag.insert(Frame::Binary(BinaryFrame::new(
        FrameId::Valid(Cow::Borrowed("GEOB")),
        payload,
    )));

    mpeg.save_to_path(path, WriteOptions::default())?;
    Ok(())
}

/// Nom du descripteur `GEOB` du tag (fourni par `triseratops`).
fn serato_descriptor() -> &'static str {
    <Markers2 as ID3Tag>::ID3_TAG
}

/// Charge utile complète du tag, produite par `triseratops` : octets de version,
/// base64 « Serato » (retours à la ligne inclus) puis remplissage nul.
fn markers2_payload(position_ms: u32) -> Vec<u8> {
    let markers2 = Markers2 {
        version: Some(SERATO_VERSION),
        size: MARKERS2_MIN_SIZE,
        content: Markers2Content {
            version: SERATO_VERSION,
            markers: vec![Marker::Cue(Cue {
                index: 0,
                position: Position {
                    millis: position_ms,
                },
                color: HOT_CUE_COLOR,
                label: String::new(),
            })],
        },
    };

    let mut payload = Vec::new();
    markers2
        .write_id3(&mut payload)
        .expect("l'écriture dans un Vec est infaillible et la version est définie");
    payload
}

/// Lit le tag ID3v2 du fichier et renvoie la charge utile `GEOB` du tag
/// « Serato Markers2 » s'il est présent.
fn read_markers2_geob(path: &Path) -> Result<Option<Vec<u8>>> {
    let mut file = std::fs::File::open(path).map_err(|error| Error::io(path, error))?;
    let mpeg = MpegFile::read_from(&mut file, ParseOptions::new())?;
    let Some(tag) = mpeg.id3v2() else {
        return Ok(None);
    };
    for frame in tag {
        if is_serato_markers2(frame) {
            if let Frame::Binary(binary) = frame {
                return Ok(Some(binary.data.clone()));
            }
        }
    }
    Ok(None)
}

/// Relit le tag écrit et confirme que le hot cue attendu y figure bien.
///
/// Toute incohérence (tag absent, structure illisible, position différente) est
/// signalée comme échec : l'aller-retour est le seul moyen de garantir que Serato
/// lira réellement le marqueur.
fn verify_markers2(path: &Path, position_ms: u32) -> Result<()> {
    let geob = read_markers2_geob(path)?
        .ok_or_else(|| Error::marker("tag « Serato Markers2 » absent après écriture".to_string()))?;

    let payload = geob_payload(&geob)
        .ok_or_else(|| Error::marker("charge utile GEOB illisible".to_string()))?;
    let parsed = Markers2::parse_id3(payload)
        .map_err(|error| Error::marker(format!("tag « Serato Markers2 » illisible : {error}")))?;
    let cue = parsed
        .cues()
        .find(|cue| cue.index == 0)
        .ok_or_else(|| Error::marker("hot cue 0 absent après écriture".to_string()))?;

    if cue.position.millis != position_ms {
        return Err(Error::marker(format!(
            "position relue {} ms au lieu de {position_ms} ms",
            cue.position.millis
        )));
    }
    Ok(())
}

/// `true` si la trame est le tag `GEOB` « Serato Markers2 ».
fn is_serato_markers2(frame: &Frame<'_>) -> bool {
    if frame.id_str() != "GEOB" {
        return false;
    }
    let Frame::Binary(binary) = frame else {
        return false;
    };
    geob_descriptor(&binary.data) == Some(serato_descriptor())
}

/// Descripteur d'un contenu `GEOB` : `[encodage][mime]\0[nom]\0[desc]\0[données]`.
fn geob_descriptor(data: &[u8]) -> Option<&str> {
    let after_encoding = data.get(1..)?;
    let after_mime = after_null(after_encoding)?;
    let after_name = after_null(after_mime)?;
    let descriptor_end = after_name.iter().position(|&byte| byte == 0)?;
    std::str::from_utf8(&after_name[..descriptor_end]).ok()
}

/// Charge utile d'un contenu `GEOB`, située après le descripteur.
fn geob_payload(data: &[u8]) -> Option<&[u8]> {
    let after_encoding = data.get(1..)?;
    let after_mime = after_null(after_encoding)?;
    let after_name = after_null(after_mime)?;
    after_null(after_name)
}

/// Renvoie la tranche suivant le premier octet nul.
fn after_null(data: &[u8]) -> Option<&[u8]> {
    let index = data.iter().position(|&byte| byte == 0)?;
    data.get(index + 1..)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_is_padded_to_minimum_size() {
        let payload = markers2_payload(1234);
        assert_eq!(payload.len(), MARKERS2_MIN_SIZE);
        assert_eq!(&payload[..2], &[0x01, 0x01]);
        // Le reste est complété par des octets nuls.
        assert_eq!(payload[MARKERS2_MIN_SIZE - 1], 0x00);
    }

    #[test]
    fn payload_roundtrips_through_triseratops() {
        let payload = markers2_payload(1234);
        let parsed = Markers2::parse_id3(&payload).expect("le tag doit se relire");
        let cue = parsed
            .cues()
            .find(|cue| cue.index == 0)
            .expect("le hot cue 0 doit être présent");
        assert_eq!(cue.position.millis, 1234);
        assert_eq!(cue.color, HOT_CUE_COLOR);
    }

    #[test]
    fn geob_descriptor_and_payload_roundtrip() {
        let payload = markers2_payload(42);
        let geob = GeneralEncapsulatedObject::new(
            TextEncoding::Latin1,
            Some(MARKERS2_MIME.to_string()),
            None,
            Some(serato_descriptor().to_string()),
            payload.clone(),
        )
        .as_bytes();

        assert_eq!(geob_descriptor(&geob), Some(serato_descriptor()));
        assert_eq!(geob_payload(&geob), Some(payload.as_slice()));
    }
}
