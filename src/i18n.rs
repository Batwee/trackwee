//! Localisation de l'interface.
//!
//! Choix de conception : la **chaîne source française sert de clé**. Un appel se
//! lit donc `tr("Paramètres")`, et toute chaîne absente de la table est renvoyée
//! telle quelle — une traduction oubliée dégrade sans jamais casser l'écran.
//!
//! Aucun fichier de traduction externe, aucune analyse à l'exécution : les
//! chaînes sont des littéraux `&'static str` compilés dans le binaire, indexés
//! une seule fois dans une [`HashMap`]. Ajouter une langue = une variante de
//! [`Lang`], une colonne dans [`TABLE`] et rien d'autre.
//!
//! La langue courante est un état global (chargé au démarrage par `main`,
//! modifiable depuis l'onglet Paramètres) : les sites d'appel n'ont donc aucune
//! plomberie à transporter.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::cli::NO_PROVIDER_HELP;

/// Langues prises en charge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    /// Anglais : repli pour toute langue du système non prise en charge.
    En,
    Fr,
    Es,
    De,
    Pt,
    It,
}

impl Lang {
    /// Langues proposées dans le sélecteur, dans l'ordre d'affichage.
    pub const ALL: [Lang; 6] = [Lang::Fr, Lang::En, Lang::Es, Lang::De, Lang::Pt, Lang::It];

    /// Nom de la langue **dans cette langue** : jamais traduit.
    pub fn label(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Fr => "Français",
            Lang::Es => "Español",
            Lang::De => "Deutsch",
            Lang::Pt => "Português",
            Lang::It => "Italiano",
        }
    }

    /// Colonne de [`TABLE`] ; `None` pour le français, qui est la langue source.
    fn column(self) -> Option<usize> {
        match self {
            Lang::Fr => None,
            Lang::En => Some(0),
            Lang::Es => Some(1),
            Lang::De => Some(2),
            Lang::Pt => Some(3),
            Lang::It => Some(4),
        }
    }

    /// Langue correspondant à une locale (`fr`, `fr-FR`, `fr_FR.UTF-8`…).
    ///
    /// Seule la langue compte : la région est ignorée (`pt-BR` → portugais).
    pub fn from_locale(locale: &str) -> Option<Lang> {
        let code: String = locale
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .take(2)
            .collect();
        match code.to_ascii_lowercase().as_str() {
            "en" => Some(Lang::En),
            "fr" => Some(Lang::Fr),
            "es" => Some(Lang::Es),
            "de" => Some(Lang::De),
            "pt" => Some(Lang::Pt),
            "it" => Some(Lang::It),
            _ => None,
        }
    }
}

/// Langue préférée du système, l'anglais par défaut.
///
/// `sys-locale` interroge la source native de chaque plateforme (préférences
/// système Windows, `NSLocale` sur macOS, variables `LC_*`/`LANG` sous Linux) :
/// indispensable pour un `.app` lancé depuis le Finder, où `LANG` est absent.
pub fn os_lang() -> Lang {
    sys_locale::get_locales()
        .find_map(|locale| Lang::from_locale(&locale))
        .unwrap_or(Lang::En)
}

// ---------------------------------------------------------------------------
// Textes de la ligne de commande
// ---------------------------------------------------------------------------

/// Description courte du programme (`--help`).
pub const CLI_ABOUT: &str =
    "Récupère une playlist Spotify (par défaut) ou YouTube et produit un dossier audio taggé, sans contournement de DRM.";
pub const CLI_HELP_URL: &str =
    "URL, URI ou identifiant de la playlist. Sans cette option, l'interface graphique s'ouvre.";
pub const CLI_HELP_SOURCE: &str =
    "Source des métadonnées de la playlist : spotify (par défaut) ou youtube.";
pub const CLI_HELP_CSV: &str =
    "Fichier CSV Exportify fournissant les métadonnées (remplace --url).";
pub const CLI_HELP_OUT: &str = "Dossier racine de sortie (le dossier de la playlist y est créé).";
pub const CLI_HELP_FORMAT: &str =
    "Conteneur visé (aucun transcodage : l'extension suit la source).";
pub const CLI_HELP_CONCURRENCY: &str = "Nombre de pistes traitées simultanément (1 à 8).";
pub const CLI_HELP_NAMING: &str = "Schéma de nommage des fichiers.";
pub const CLI_HELP_LAYOUT: &str = "Rangement en sous-dossiers.";
pub const CLI_HELP_ASCII: &str = "Translittère les noms de fichiers en ASCII.";
pub const CLI_HELP_OVERWRITE: &str = "Écrase les fichiers déjà présents.";
pub const CLI_HELP_MIN_SCORE: &str =
    "Score de correspondance minimal (0.0 à 1.0) avant signalement.";
pub const CLI_HELP_REJECT_UNCERTAIN: &str =
    "Rejette les correspondances incertaines au lieu de les télécharger.";

/// Traductions indexées par la chaîne source française.
///
/// Colonnes : anglais, espagnol, allemand, portugais, italien.
type Entry = (&'static str, [&'static str; 5]);
type Table = &'static [Entry];

/// Table des traductions.
///
/// Les chaînes à trous (`{}`) sont des gabarits destinés à [`tr_fmt`].
/// Les lignes dont la clé française existe aussi dans `trackwee` y sont
/// reprises **à l'identique**, pour que les deux applications parlent d'une
/// seule voix.
static TABLE: Table = &[
    // ----- Barre latérale / réglages -----
    (
        "Paramètres d'export",
        [
            "Export settings",
            "Ajustes de exportación",
            "Export-Einstellungen",
            "Configurações de exportação",
            "Impostazioni di esportazione",
        ],
    ),
    (
        "Langue",
        ["Language", "Idioma", "Sprache", "Idioma", "Lingua"],
    ),
    (
        "Paramètres",
        ["Settings", "Ajustes", "Einstellungen", "Configurações", "Impostazioni"],
    ),
    ("À propos", ["About", "Acerca de", "Über", "Sobre", "Informazioni"]),
    (
        "Voir sur GitHub",
        [
            "View on GitHub",
            "Ver en GitHub",
            "Auf GitHub ansehen",
            "Ver no GitHub",
            "Vedi su GitHub",
        ],
    ),
    (
        "Développé par Baptiste Garay (Montpellier — enseignant en informatique, développeur, maintenance informatique).",
        [
            "Developed by Baptiste Garay (Montpellier — computer science teacher, developer, IT maintenance).",
            "Desarrollado por Baptiste Garay (Montpellier — profesor de informática, desarrollador, mantenimiento informático).",
            "Entwickelt von Baptiste Garay (Montpellier — Informatiklehrer, Entwickler, IT-Wartung).",
            "Desenvolvido por Baptiste Garay (Montpellier — professor de informática, programador, manutenção informática).",
            "Sviluppato da Baptiste Garay (Montpellier — insegnante di informatica, sviluppatore, manutenzione informatica).",
        ],
    ),
    (
        "Dossier de sortie",
        [
            "Output folder",
            "Carpeta de salida",
            "Ausgabeordner",
            "Pasta de saída",
            "Cartella di output",
        ],
    ),
    ("Changer", ["Change", "Cambiar", "Ändern", "Alterar", "Cambia"]),
    (
        "Format de fichier",
        [
            "File format",
            "Formato de archivo",
            "Dateiformat",
            "Formato do ficheiro",
            "Formato file",
        ],
    ),
    (
        "Variante sans perte (WAV / FLAC)",
        [
            "Lossless variant (WAV / FLAC)",
            "Variante sin pérdidas (WAV / FLAC)",
            "Verlustfreie Variante (WAV / FLAC)",
            "Variante sem perdas (WAV / FLAC)",
            "Variante lossless (WAV / FLAC)",
        ],
    ),
    (
        "Options avancées",
        [
            "Advanced options",
            "Opciones avanzadas",
            "Erweiterte Optionen",
            "Opções avançadas",
            "Opzioni avanzate",
        ],
    ),
    ("Workers", ["Workers", "Workers", "Worker", "Workers", "Worker"]),
    (
        "Accepter les incertains",
        [
            "Accept uncertain matches",
            "Aceptar coincidencias inciertas",
            "Unsichere Treffer akzeptieren",
            "Aceitar correspondências incertas",
            "Accetta corrispondenze incerte",
        ],
    ),
    (
        "Artiste - Titre.{}",
        [
            "Artist - Title.{}",
            "Artista - Título.{}",
            "Künstler - Titel.{}",
            "Artista - Título.{}",
            "Artista - Titolo.{}",
        ],
    ),
    // ----- Zone principale / CSV Exportify -----
    (
        "Pas encore de fichier CSV ?",
        [
            "No CSV file yet?",
            "¿Aún sin archivo CSV?",
            "Noch keine CSV-Datei?",
            "Ainda sem ficheiro CSV?",
            "Ancora nessun file CSV?",
        ],
    ),
    (
        "1. Connectez-vous sur Exportify  •  2. Exportez la playlist  •  3. Déposez le CSV ici",
        [
            "1. Sign in to Exportify  •  2. Export the playlist  •  3. Drop the CSV here",
            "1. Inicia sesión en Exportify  •  2. Exporta la lista  •  3. Suelta el CSV aquí",
            "1. Bei Exportify anmelden  •  2. Playlist exportieren  •  3. CSV hier ablegen",
            "1. Inicie sessão no Exportify  •  2. Exporte a playlist  •  3. Largue o CSV aqui",
            "1. Accedi a Exportify  •  2. Esporta la playlist  •  3. Trascina qui il CSV",
        ],
    ),
    (
        "Ouvrir Exportify",
        ["Open Exportify", "Abrir Exportify", "Exportify öffnen", "Abrir Exportify", "Apri Exportify"],
    ),
    (
        "Parcourir un CSV",
        [
            "Browse for a CSV",
            "Buscar un CSV",
            "CSV durchsuchen",
            "Procurar um CSV",
            "Sfoglia un CSV",
        ],
    ),
    (
        "Charger une playlist démo",
        [
            "Load a demo playlist",
            "Cargar una lista de demostración",
            "Demo-Playlist laden",
            "Carregar uma playlist de demonstração",
            "Carica una playlist demo",
        ],
    ),
    (
        "Charger une autre",
        ["Load another", "Cargar otra", "Andere laden", "Carregar outra", "Carica un'altra"],
    ),
    (
        "Déposez votre fichier .csv Exportify ici",
        [
            "Drop your Exportify .csv file here",
            "Suelta aquí tu archivo .csv de Exportify",
            "Legen Sie Ihre Exportify-.csv-Datei hier ab",
            "Largue aqui o seu ficheiro .csv Exportify",
            "Trascina qui il tuo file .csv di Exportify",
        ],
    ),
    (
        "Track Name • Artist Name(s) • Album Name • Duration (ms) — colonnes détectées automatiquement",
        [
            "Track Name • Artist Name(s) • Album Name • Duration (ms) — columns detected automatically",
            "Track Name • Artist Name(s) • Album Name • Duration (ms) — columnas detectadas automáticamente",
            "Track Name • Artist Name(s) • Album Name • Duration (ms) — Spalten automatisch erkannt",
            "Track Name • Artist Name(s) • Album Name • Duration (ms) — colunas detetadas automaticamente",
            "Track Name • Artist Name(s) • Album Name • Duration (ms) — colonne rilevate automaticamente",
        ],
    ),
    // ----- Carte playlist / progression -----
    (
        "{} / {} titres sélectionnés  •  {}  •  {}",
        [
            "{} / {} tracks selected  •  {}  •  {}",
            "{} / {} pistas seleccionadas  •  {}  •  {}",
            "{} / {} Titel ausgewählt  •  {}  •  {}",
            "{} / {} títulos selecionados  •  {}  •  {}",
            "{} / {} brani selezionati  •  {}  •  {}",
        ],
    ),
    (
        "{} réussi(s)  •  {} incertain(s)  •  {} échec(s)",
        [
            "{} succeeded  •  {} uncertain  •  {} failed",
            "{} correctos  •  {} inciertos  •  {} fallidos",
            "{} erfolgreich  •  {} ungewiss  •  {} fehlgeschlagen",
            "{} com êxito  •  {} incertos  •  {} falhados",
            "{} riusciti  •  {} incerti  •  {} non riusciti",
        ],
    ),
    (
        "Export terminé",
        [
            "Export finished",
            "Exportación completada",
            "Export abgeschlossen",
            "Exportação concluída",
            "Esportazione completata",
        ],
    ),
    ("Prêt", ["Ready", "Listo", "Bereit", "Pronto", "Pronto"]),
    (
        "{} / {} terminés ({}%)",
        [
            "{} / {} done ({}%)",
            "{} / {} completados ({}%)",
            "{} / {} abgeschlossen ({}%)",
            "{} / {} concluídos ({}%)",
            "{} / {} completati ({}%)",
        ],
    ),
    // ----- Messages / toasts -----
    (
        "Sélectionnez au moins un titre à convertir.",
        [
            "Select at least one track to convert.",
            "Selecciona al menos un título para convertir.",
            "Wählen Sie mindestens einen Titel zum Konvertieren aus.",
            "Selecione pelo menos um título para converter.",
            "Seleziona almeno un brano da convertire.",
        ],
    ),
    (
        "Déposez un fichier CSV Exportify ou renseignez une URL Spotify.",
        [
            "Drop an Exportify CSV file or enter a Spotify URL.",
            "Suelta un archivo CSV Exportify o introduce una URL de Spotify.",
            "Legen Sie eine Exportify-CSV-Datei ab oder geben Sie eine Spotify-URL ein.",
            "Largue um ficheiro CSV Exportify ou introduza um URL do Spotify.",
            "Trascina un file CSV Exportify o inserisci un URL di Spotify.",
        ],
    ),
    (
        "Piste remplacée.",
        [
            "Track replaced.",
            "Pista sustituida.",
            "Titel ersetzt.",
            "Título substituído.",
            "Brano sostituito.",
        ],
    ),
    (
        "Piste remplacée (source non officielle).",
        [
            "Track replaced (unofficial source).",
            "Pista sustituida (fuente no oficial).",
            "Titel ersetzt (inoffizielle Quelle).",
            "Título substituído (fonte não oficial).",
            "Brano sostituito (fonte non ufficiale).",
        ],
    ),
    (
        "Le remplacement a échoué.",
        [
            "The replacement failed.",
            "La sustitución ha fallado.",
            "Das Ersetzen ist fehlgeschlagen.",
            "A substituição falhou.",
            "La sostituzione non è riuscita.",
        ],
    ),
    (
        "Terminé : {} réussi(s), {} incertain(s), {} échec(s).",
        [
            "Done: {} succeeded, {} uncertain, {} failed.",
            "Completado: {} correctos, {} inciertos, {} fallidos.",
            "Fertig: {} erfolgreich, {} ungewiss, {} fehlgeschlagen.",
            "Concluído: {} com êxito, {} incertos, {} falhados.",
            "Completato: {} riusciti, {} incerti, {} non riusciti.",
        ],
    ),
    (
        "Seuls les fichiers .csv Exportify sont acceptés.",
        [
            "Only Exportify .csv files are accepted.",
            "Solo se aceptan archivos .csv de Exportify.",
            "Es werden nur Exportify-.csv-Dateien akzeptiert.",
            "Só são aceites ficheiros .csv Exportify.",
            "Sono accettati solo file .csv di Exportify.",
        ],
    ),
    (
        "{} piste(s) chargée(s).",
        [
            "{} track(s) loaded.",
            "{} pista(s) cargada(s).",
            "{} Titel geladen.",
            "{} título(s) carregado(s).",
            "{} brano(i) caricato(i).",
        ],
    ),
    (
        "Arrêt demandé : les pistes en cours se terminent.",
        [
            "Stop requested: tracks in progress will finish.",
            "Detención solicitada: las pistas en curso finalizarán.",
            "Stopp angefordert: laufende Titel werden abgeschlossen.",
            "Paragem solicitada: os títulos em curso vão terminar.",
            "Interruzione richiesta: i brani in corso verranno completati.",
        ],
    ),
    (
        "Impossible de démarrer le runtime asynchrone : {}",
        [
            "Failed to start the async runtime: {}",
            "No se pudo iniciar el runtime asíncrono: {}",
            "Asynchrone Laufzeit konnte nicht gestartet werden: {}",
            "Não foi possível iniciar o runtime assíncrono: {}",
            "Impossibile avviare il runtime asincrono: {}",
        ],
    ),
    (
        "Erreur d'interface : {}",
        [
            "Interface error: {}",
            "Error de interfaz: {}",
            "Schnittstellenfehler: {}",
            "Erro de interface: {}",
            "Errore dell'interfaccia: {}",
        ],
    ),
    // ----- Barre d'actions -----
    (
        "Téléchargement en cours…",
        [
            "Download in progress…",
            "Descarga en curso…",
            "Download läuft…",
            "Transferência em curso…",
            "Download in corso…",
        ],
    ),
    (
        "Prêt — Aucun téléchargement en cours",
        [
            "Ready — No download in progress",
            "Listo — Ninguna descarga en curso",
            "Bereit — Kein Download aktiv",
            "Pronto — Nenhuma transferência em curso",
            "Pronto — Nessun download in corso",
        ],
    ),
    (
        "Arrêter le téléchargement",
        [
            "Stop the download",
            "Detener la descarga",
            "Download stoppen",
            "Parar a transferência",
            "Interrompi il download",
        ],
    ),
    (
        "Lancer le téléchargement",
        [
            "Start the download",
            "Iniciar la descarga",
            "Download starten",
            "Iniciar a transferência",
            "Avvia il download",
        ],
    ),
    (
        "Ouvrir le dossier",
        ["Open folder", "Abrir carpeta", "Ordner öffnen", "Abrir pasta", "Apri cartella"],
    ),
    // ----- Confirmation d'arrêt -----
    (
        "Êtes-vous sûr de vouloir arrêter le téléchargement ?",
        [
            "Are you sure you want to stop the download?",
            "¿Seguro que quieres detener la descarga?",
            "Möchten Sie den Download wirklich stoppen?",
            "Tem a certeza de que quer parar a transferência?",
            "Vuoi davvero interrompere il download?",
        ],
    ),
    (
        "Les pistes déjà terminées sont conservées.",
        [
            "Already finished tracks are kept.",
            "Las pistas ya terminadas se conservan.",
            "Bereits abgeschlossene Titel bleiben erhalten.",
            "Os títulos já concluídos são mantidos.",
            "I brani già completati vengono conservati.",
        ],
    ),
    (
        "Oui, arrêter",
        ["Yes, stop", "Sí, detener", "Ja, stoppen", "Sim, parar", "Sì, interrompi"],
    ),
    ("Annuler", ["Cancel", "Cancelar", "Abbrechen", "Cancelar", "Annulla"]),
    // ----- Tableau des pistes -----
    ("SOURCE", ["SOURCE", "FUENTE", "QUELLE", "FONTE", "FONTE"]),
    (
        "TITRE / ARTISTE",
        [
            "TITLE / ARTIST",
            "TÍTULO / ARTISTA",
            "TITEL / KÜNSTLER",
            "TÍTULO / ARTISTA",
            "TITOLO / ARTISTA",
        ],
    ),
    ("ALBUM", ["ALBUM", "ÁLBUM", "ALBUM", "ÁLBUM", "ALBUM"]),
    (
        "DURÉE",
        ["DURATION", "DURACIÓN", "DAUER", "DURAÇÃO", "DURATA"],
    ),
    ("STATUT", ["STATUS", "ESTADO", "STATUS", "ESTADO", "STATO"]),
    ("FICHIER", ["FILE", "ARCHIVO", "DATEI", "FICHEIRO", "FILE"]),
    (
        "Ouvrir la vidéo source",
        [
            "Open source video",
            "Abrir el vídeo de origen",
            "Quellvideo öffnen",
            "Abrir o vídeo de origem",
            "Apri il video di origine",
        ],
    ),
    // ----- Statuts de piste -----
    ("En attente", ["Waiting", "En espera", "Wartet", "Aguardando", "In attesa"]),
    (
        "Recherche yt-dlp",
        ["Searching yt-dlp", "Buscando yt-dlp", "yt-dlp-Suche", "A pesquisar yt-dlp", "Ricerca yt-dlp"],
    ),
    (
        "Téléchargement",
        ["Downloading", "Descargando", "Wird geladen", "A transferir", "Scaricamento"],
    ),
    ("✔ Terminé", ["✔ Done", "✔ Completado", "✔ Fertig", "✔ Concluído", "✔ Completato"]),
    ("Incertain", ["Uncertain", "Incierto", "Ungewiss", "Incerto", "Incerto"]),
    (
        "Échec",
        ["Failed", "Error", "Fehlgeschlagen", "Falhou", "Non riuscito"],
    ),
    // ----- Actions de ligne -----
    ("Remplacement…", [
        "Replacing…",
        "Sustituyendo…",
        "Wird ersetzt…",
        "A substituir…",
        "Sostituzione…",
    ]),
    ("▶ Écouter", ["▶ Listen", "▶ Escuchar", "▶ Anhören", "▶ Ouvir", "▶ Ascolta"]),
    (
        "↻ Remplacer",
        ["↻ Replace", "↻ Sustituir", "↻ Ersetzen", "↻ Substituir", "↻ Sostituisci"],
    ),
    (
        "↻ Réessayer",
        ["↻ Retry", "↻ Reintentar", "↻ Erneut versuchen", "↻ Tentar novamente", "↻ Riprova"],
    ),
    // ----- Textes de la ligne de commande -----
    (CLI_ABOUT, [
        "Fetches a Spotify (default) or YouTube playlist and builds a tagged audio folder, without DRM circumvention.",
        "Obtiene una lista de Spotify (por defecto) o YouTube y crea una carpeta de audio etiquetada, sin eludir el DRM.",
        "Ruft eine Spotify- (Standard) oder YouTube-Playlist ab und erstellt einen getaggten Audio-Ordner, ohne DRM-Umgehung.",
        "Obtém uma playlist do Spotify (predefinição) ou do YouTube e cria uma pasta de áudio etiquetada, sem contornar o DRM.",
        "Recupera una playlist Spotify (predefinita) o YouTube e crea una cartella audio con tag, senza aggirare il DRM.",
    ]),
    (CLI_HELP_SOURCE, [
        "Playlist metadata source: spotify (default) or youtube.",
        "Origen de los metadatos de la lista: spotify (por defecto) o youtube.",
        "Quelle der Playlist-Metadaten: spotify (Standard) oder youtube.",
        "Origem dos metadados da playlist: spotify (predefinição) ou youtube.",
        "Origine dei metadati della playlist: spotify (predefinita) o youtube.",
    ]),
    (CLI_HELP_URL, [
        "Playlist URL, URI or ID. Without this option, the graphical interface opens.",
        "URL, URI o identificador de la lista. Sin esta opción, se abre la interfaz gráfica.",
        "URL, URI oder ID der Playlist. Ohne diese Option öffnet sich die grafische Oberfläche.",
        "URL, URI ou ID da playlist. Sem esta opção, abre-se a interface gráfica.",
        "URL, URI o ID della playlist. Senza questa opzione si apre l'interfaccia grafica.",
    ]),
    (CLI_HELP_CSV, [
        "Exportify CSV file providing the metadata (replaces --url).",
        "Archivo CSV Exportify que proporciona los metadatos (reemplaza a --url).",
        "Exportify-CSV-Datei mit den Metadaten (ersetzt --url).",
        "Ficheiro CSV Exportify com os metadados (substitui --url).",
        "File CSV Exportify con i metadati (sostituisce --url).",
    ]),
    (CLI_HELP_OUT, [
        "Output root folder (the playlist folder is created inside it).",
        "Carpeta raíz de salida (la carpeta de la lista se crea dentro).",
        "Ausgabe-Stammordner (der Playlist-Ordner wird darin erstellt).",
        "Pasta raiz de saída (a pasta da playlist é criada dentro).",
        "Cartella radice di output (la cartella della playlist viene creata al suo interno).",
    ]),
    (CLI_HELP_FORMAT, [
        "Target container (no transcoding: the extension follows the source).",
        "Contenedor de destino (sin transcodificación: la extensión sigue a la fuente).",
        "Zielcontainer (keine Transkodierung: die Erweiterung folgt der Quelle).",
        "Contentor de destino (sem transcodificação: a extensão segue a fonte).",
        "Contenitore di destinazione (nessuna transcodifica: l'estensione segue la fonte).",
    ]),
    (CLI_HELP_CONCURRENCY, [
        "Number of tracks processed simultaneously (1 to 8).",
        "Número de pistas procesadas simultáneamente (1 a 8).",
        "Anzahl gleichzeitig verarbeiteter Titel (1 bis 8).",
        "Número de títulos processados simultaneamente (1 a 8).",
        "Numero di brani elaborati contemporaneamente (da 1 a 8).",
    ]),
    (CLI_HELP_NAMING, [
        "File naming scheme.",
        "Esquema de nombres de archivo.",
        "Dateinamensschema.",
        "Esquema de nomes de ficheiros.",
        "Schema di denominazione dei file.",
    ]),
    (CLI_HELP_LAYOUT, [
        "Subfolder arrangement.",
        "Organización en subcarpetas.",
        "Anordnung in Unterordnern.",
        "Organização em subpastas.",
        "Organizzazione in sottocartelle.",
    ]),
    (CLI_HELP_ASCII, [
        "Transliterates file names to ASCII.",
        "Translitera los nombres de archivo a ASCII.",
        "Transkribiert Dateinamen in ASCII.",
        "Translitera os nomes de ficheiros para ASCII.",
        "Traslittera i nomi dei file in ASCII.",
    ]),
    (CLI_HELP_OVERWRITE, [
        "Overwrites existing files.",
        "Sobrescribe los archivos existentes.",
        "Überschreibt vorhandene Dateien.",
        "Substitui os ficheiros existentes.",
        "Sovrascrive i file esistenti.",
    ]),
    (CLI_HELP_MIN_SCORE, [
        "Minimum match score (0.0 to 1.0) before flagging.",
        "Puntuación de coincidencia mínima (0.0 a 1.0) antes de señalarla.",
        "Minimaler Übereinstimmungswert (0.0 bis 1.0) vor der Kennzeichnung.",
        "Pontuação mínima de correspondência (0.0 a 1.0) antes de sinalizar.",
        "Punteggio minimo di corrispondenza (0.0–1.0) prima della segnalazione.",
    ]),
    (CLI_HELP_REJECT_UNCERTAIN, [
        "Rejects uncertain matches instead of downloading them.",
        "Rechaza las coincidencias inciertas en lugar de descargarlas.",
        "Lehnt unsichere Treffer ab, statt sie herunterzuladen.",
        "Rejeita as correspondências incertas em vez de as transferir.",
        "Rifiuta le corrispondenze incerte invece di scaricarle.",
    ]),
    (NO_PROVIDER_HELP, [
        "No audio source is configured.\n\nSet at least one environment variable:\n  • yt-dlp                   installed on the PATH (or TRACKWEE_YTDLP=<path>), ffmpeg required\n  • TRACKWEE_LOCAL_INDEX          folder of a local audio library to index\n  • TRACKWEE_EXTERNAL_SEARCH_CMD  command printing “title<TAB>artist<TAB>duration_ms<TAB>locator”\n  • TRACKWEE_EXTERNAL_FETCH_CMD   command fetching a locator to {out} (placeholders: {locator}, {out}, {ext})\n\nThe yt-dlp provider is enabled by default: install yt-dlp and ffmpeg to\ndownload the audio; set TRACKWEE_YTDLP= (empty) to disable it.",
        "No hay ninguna fuente de audio configurada.\n\nDefine al menos una variable de entorno:\n  • yt-dlp                   instalado en el PATH (o TRACKWEE_YTDLP=<ruta>), se requiere ffmpeg\n  • TRACKWEE_LOCAL_INDEX          carpeta de una biblioteca de audio local que indexar\n  • TRACKWEE_EXTERNAL_SEARCH_CMD  comando que imprime «título<TAB>artista<TAB>duración_ms<TAB>locator»\n  • TRACKWEE_EXTERNAL_FETCH_CMD   comando que obtiene un locator hacia {out} (marcadores: {locator}, {out}, {ext})\n\nEl proveedor yt-dlp está activado por defecto: instala yt-dlp y ffmpeg para\ndescargar el audio; define TRACKWEE_YTDLP= (vacío) para desactivarlo.",
        "Es ist keine Audioquelle konfiguriert.\n\nLegen Sie mindestens eine Umgebungsvariable fest:\n  • yt-dlp                   im PATH installiert (oder TRACKWEE_YTDLP=<Pfad>), ffmpeg erforderlich\n  • TRACKWEE_LOCAL_INDEX          Ordner einer zu indexierenden lokalen Audiobibliothek\n  • TRACKWEE_EXTERNAL_SEARCH_CMD  Befehl, der „Titel<TAB>Künstler<TAB>Dauer_ms<TAB>locator“ ausgibt\n  • TRACKWEE_EXTERNAL_FETCH_CMD   Befehl, der einen locator nach {out} holt (Platzhalter: {locator}, {out}, {ext})\n\nDer yt-dlp-Provider ist standardmäßig aktiviert: installieren Sie yt-dlp und\nffmpeg, um das Audio herunterzuladen; setzen Sie TRACKWEE_YTDLP= (leer) zum Deaktivieren.",
        "Não está configurada nenhuma fonte de áudio.\n\nDefina pelo menos uma variável de ambiente:\n  • yt-dlp                   instalado no PATH (ou TRACKWEE_YTDLP=<caminho>), ffmpeg necessário\n  • TRACKWEE_LOCAL_INDEX          pasta de uma biblioteca de áudio local a indexar\n  • TRACKWEE_EXTERNAL_SEARCH_CMD  comando que imprime «título<TAB>artista<TAB>duração_ms<TAB>locator»\n  • TRACKWEE_EXTERNAL_FETCH_CMD   comando que obtém um locator para {out} (marcadores: {locator}, {out}, {ext})\n\nO fornecedor yt-dlp está ativado por predefinição: instale yt-dlp e ffmpeg para\ntransferir o áudio; defina TRACKWEE_YTDLP= (vazio) para o desativar.",
        "Non è configurata alcuna sorgente audio.\n\nImposta almeno una variabile d'ambiente:\n  • yt-dlp                   installato nel PATH (o TRACKWEE_YTDLP=<percorso>), ffmpeg richiesto\n  • TRACKWEE_LOCAL_INDEX          cartella di una libreria audio locale da indicizzare\n  • TRACKWEE_EXTERNAL_SEARCH_CMD  comando che stampa «titolo<TAB>artista<TAB>durata_ms<TAB>locator»\n  • TRACKWEE_EXTERNAL_FETCH_CMD   comando che recupera un locator verso {out} (segnaposto: {locator}, {out}, {ext})\n\nIl provider yt-dlp è attivo per impostazione predefinita: installa yt-dlp e\nffmpeg per scaricare l'audio; imposta TRACKWEE_YTDLP= (vuoto) per disattivarlo.",
    ]),
    (
        "Aucune source fournie : passez --url ou --csv, ou lancez l'interface graphique.",
        [
            "No source provided: pass --url or --csv, or launch the graphical interface.",
            "No se proporcionó ninguna fuente: usa --url o --csv, o abre la interfaz gráfica.",
            "Keine Quelle angegeben: übergeben Sie --url oder --csv oder starten Sie die grafische Oberfläche.",
            "Nenhuma fonte fornecida: use --url ou --csv, ou abra a interface gráfica.",
            "Nessuna fonte fornita: usa --url o --csv oppure avvia l'interfaccia grafica.",
        ],
    ),
    (
        "Liste plate.",
        ["Flat list.", "Lista plana.", "Flache Liste.", "Lista plana.", "Elenco piatto."],
    ),
    (
        "Un sous-dossier par artiste.",
        [
            "One subfolder per artist.",
            "Una subcarpeta por artista.",
            "Ein Unterordner pro Künstler.",
            "Uma subpasta por artista.",
            "Una sottocartella per artista.",
        ],
    ),
    (
        "Un sous-dossier par album.",
        [
            "One subfolder per album.",
            "Una subcarpeta por álbum.",
            "Ein Unterordner pro Album.",
            "Uma subpasta por álbum.",
            "Una sottocartella per album.",
        ],
    ),
    (
        "Un sous-dossier `Artiste/Album`.",
        [
            "One subfolder `Artist/Album`.",
            "Una subcarpeta `Artista/Álbum`.",
            "Ein Unterordner `Künstler/Album`.",
            "Uma subpasta `Artista/Álbum`.",
            "Una sottocartella `Artista/Album`.",
        ],
    ),
    (
        "Configuration invalide : {}",
        [
            "Invalid configuration: {}",
            "Configuración no válida: {}",
            "Ungültige Konfiguration: {}",
            "Configuração inválida: {}",
            "Configurazione non valida: {}",
        ],
    ),
    (
        "Chargement des providers impossible : {}",
        [
            "Failed to load providers: {}",
            "No se pudieron cargar los proveedores: {}",
            "Provider konnten nicht geladen werden: {}",
            "Não foi possível carregar os fornecedores: {}",
            "Impossibile caricare i provider: {}",
        ],
    ),
    (
        "Providers actifs : {}",
        [
            "Active providers: {}",
            "Proveedores activos: {}",
            "Aktive Provider: {}",
            "Fornecedores ativos: {}",
            "Provider attivi: {}",
        ],
    ),
    (
        "Lecture du CSV impossible : {}",
        [
            "Failed to read the CSV: {}",
            "No se pudo leer el CSV: {}",
            "CSV konnte nicht gelesen werden: {}",
            "Não foi possível ler o CSV: {}",
            "Impossibile leggere il CSV: {}",
        ],
    ),
    (
        "Initialisation du client Spotify impossible : {}",
        [
            "Failed to initialize the Spotify client: {}",
            "No se pudo inicializar el cliente de Spotify: {}",
            "Spotify-Client konnte nicht initialisiert werden: {}",
            "Não foi possível inicializar o cliente Spotify: {}",
            "Impossibile inizializzare il client Spotify: {}",
        ],
    ),
    (
        "Avertissement : aucun identifiant Spotify (SPOTIFY_CLIENT_ID / SPOTIFY_CLIENT_SECRET) ; repli sur les métadonnées publiques (liste de pistes partielle possible).",
        [
            "Warning: no Spotify credentials (SPOTIFY_CLIENT_ID / SPOTIFY_CLIENT_SECRET); falling back to public metadata (partial track list possible).",
            "Advertencia: sin credenciales de Spotify (SPOTIFY_CLIENT_ID / SPOTIFY_CLIENT_SECRET); se usan los metadatos públicos (lista de pistas posiblemente parcial).",
            "Warnung: keine Spotify-Zugangsdaten (SPOTIFY_CLIENT_ID / SPOTIFY_CLIENT_SECRET); Rückgriff auf öffentliche Metadaten (möglicherweise unvollständige Titelliste).",
            "Aviso: sem credenciais Spotify (SPOTIFY_CLIENT_ID / SPOTIFY_CLIENT_SECRET); recurso a metadados públicos (lista de títulos possivelmente parcial).",
            "Avviso: nessuna credenziale Spotify (SPOTIFY_CLIENT_ID / SPOTIFY_CLIENT_SECRET); ripiego sui metadati pubblici (elenco brani possibilmente parziale).",
        ],
    ),
    (
        "Récupération de la playlist impossible : {}",
        [
            "Failed to fetch the playlist: {}",
            "No se pudo obtener la lista: {}",
            "Playlist konnte nicht abgerufen werden: {}",
            "Não foi possível obter a playlist: {}",
            "Impossibile recuperare la playlist: {}",
        ],
    ),
    (
        "Playlist « {} » : {} piste(s).",
        [
            "Playlist \"{}\": {} track(s).",
            "Lista «{}»: {} pista(s).",
            "Playlist „{}“: {} Titel.",
            "Playlist «{}»: {} título(s).",
            "Playlist «{}»: {} brani.",
        ],
    ),
    (
        "Annulation demandée…",
        [
            "Cancellation requested…",
            "Cancelación solicitada…",
            "Abbruch angefordert…",
            "Cancelamento solicitado…",
            "Annullamento richiesto…",
        ],
    ),
    (
        "Initialisation du pipeline impossible : {}",
        [
            "Failed to initialize the pipeline: {}",
            "No se pudo inicializar el pipeline: {}",
            "Pipeline konnte nicht initialisiert werden: {}",
            "Não foi possível inicializar o pipeline: {}",
            "Impossibile inizializzare la pipeline: {}",
        ],
    ),
    (
        "Dossier de sortie : {}",
        [
            "Output folder: {}",
            "Carpeta de salida: {}",
            "Ausgabeordner: {}",
            "Pasta de saída: {}",
            "Cartella di output: {}",
        ],
    ),
    (
        "Échec du traitement : {}",
        [
            "Processing failed: {}",
            "El procesamiento ha fallado: {}",
            "Verarbeitung fehlgeschlagen: {}",
            "O processamento falhou: {}",
            "Elaborazione non riuscita: {}",
        ],
    ),
    (
        "  [{}] résolution de « {} »…",
        [
            "  [{}] resolving \"{}\"…",
            "  [{}] resolviendo «{}»…",
            "  [{}] Auflösen von „{}“…",
            "  [{}] a resolver «{}»…",
            "  [{}] risoluzione di «{}»…",
        ],
    ),
    (
        "  [{}] source retenue : {} (score {}).",
        [
            "  [{}] source selected: {} (score {}).",
            "  [{}] fuente elegida: {} (puntuación {}).",
            "  [{}] gewählte Quelle: {} (Score {}).",
            "  [{}] fonte escolhida: {} (pontuação {}).",
            "  [{}] fonte scelta: {} (punteggio {}).",
        ],
    ),
    (
        "  [{}] fichier téléchargé (écoutable).",
        [
            "  [{}] file downloaded (playable).",
            "  [{}] archivo descargado (reproducible).",
            "  [{}] Datei heruntergeladen (abspielbar).",
            "  [{}] ficheiro transferido (reproduzível).",
            "  [{}] file scaricato (riproducibile).",
        ],
    ),
    ("  [{}] {}.", ["  [{}] {}.", "  [{}] {}.", "  [{}] {}.", "  [{}] {}.", "  [{}] {}."]),
    (
        "Rapport écrit : {}",
        [
            "Report written: {}",
            "Informe escrito: {}",
            "Bericht geschrieben: {}",
            "Relatório escrito: {}",
            "Report scritto: {}",
        ],
    ),
    (
        "Terminé : {} réussi(s), {} incertain(s), {} échec(s) sur {}.",
        [
            "Done: {} succeeded, {} uncertain, {} failed out of {}.",
            "Completado: {} correctos, {} inciertos, {} fallidos de {}.",
            "Fertig: {} erfolgreich, {} ungewiss, {} von {} fehlgeschlagen.",
            "Concluído: {} com êxito, {} incertos, {} falhados de {}.",
            "Completato: {} riusciti, {} incerti, {} non riusciti su {}.",
        ],
    ),
    ("réussi", ["succeeded", "correcto", "erfolgreich", "com êxito", "riuscito"]),
    (
        "incertain (source non officielle)",
        [
            "uncertain (unofficial source)",
            "incierto (fuente no oficial)",
            "ungewiss (inoffizielle Quelle)",
            "incerto (fonte não oficial)",
            "incerto (fonte non ufficiale)",
        ],
    ),
    ("échec", ["failed", "fallido", "fehlgeschlagen", "falhado", "non riuscito"]),
    // ----- Messages d'erreur (describe_error) -----
    (
        "Identifiants Spotify absents (SPOTIFY_CLIENT_ID / SPOTIFY_CLIENT_SECRET).",
        [
            "Spotify credentials missing (SPOTIFY_CLIENT_ID / SPOTIFY_CLIENT_SECRET).",
            "Faltan las credenciales de Spotify (SPOTIFY_CLIENT_ID / SPOTIFY_CLIENT_SECRET).",
            "Spotify-Zugangsdaten fehlen (SPOTIFY_CLIENT_ID / SPOTIFY_CLIENT_SECRET).",
            "Faltam as credenciais Spotify (SPOTIFY_CLIENT_ID / SPOTIFY_CLIENT_SECRET).",
            "Credenziali Spotify mancanti (SPOTIFY_CLIENT_ID / SPOTIFY_CLIENT_SECRET).",
        ],
    ),
    (
        "Référence de playlist invalide : {}",
        [
            "Invalid playlist reference: {}",
            "Referencia de lista no válida: {}",
            "Ungültige Playlist-Referenz: {}",
            "Referência de playlist inválida: {}",
            "Riferimento della playlist non valido: {}",
        ],
    ),
    (
        "Fichier CSV Exportify invalide : {}",
        [
            "Invalid Exportify CSV file: {}",
            "Archivo CSV Exportify no válido: {}",
            "Ungültige Exportify-CSV-Datei: {}",
            "Ficheiro CSV Exportify inválido: {}",
            "File CSV Exportify non valido: {}",
        ],
    ),
    (
        "L'API Spotify a répondu avec le statut {}.",
        [
            "The Spotify API responded with status {}.",
            "La API de Spotify respondió con el estado {}.",
            "Die Spotify-API antwortete mit Status {}.",
            "A API do Spotify respondeu com o estado {}.",
            "L'API di Spotify ha risposto con stato {}.",
        ],
    ),
    (
        "Authentification Spotify refusée (statut {}). Vérifiez vos identifiants.",
        [
            "Spotify authentication refused (status {}). Check your credentials.",
            "Autenticación de Spotify rechazada (estado {}). Comprueba tus credenciales.",
            "Spotify-Authentifizierung abgelehnt (Status {}). Prüfen Sie Ihre Zugangsdaten.",
            "Autenticação Spotify recusada (estado {}). Verifique as suas credenciais.",
            "Autenticazione Spotify rifiutata (stato {}). Verifica le tue credenziali.",
        ],
    ),
    (
        "La playlist ne contient aucune piste exploitable.",
        [
            "The playlist contains no usable track.",
            "La lista no contiene ninguna pista utilizable.",
            "Die Playlist enthält keinen nutzbaren Titel.",
            "A playlist não contém nenhum título utilizável.",
            "La playlist non contiene alcun brano utilizzabile.",
        ],
    ),
    (
        "Métadonnées publiques indisponibles pour {} ; configurez des identifiants Spotify.",
        [
            "Public metadata unavailable for {}; configure Spotify credentials.",
            "Metadatos públicos no disponibles para {}; configura credenciales de Spotify.",
            "Öffentliche Metadaten für {} nicht verfügbar; konfigurieren Sie Spotify-Zugangsdaten.",
            "Metadados públicos indisponíveis para {}; configure credenciais Spotify.",
            "Metadati pubblici non disponibili per {}; configura le credenziali Spotify.",
        ],
    ),
    (
        "Erreur réseau : {}",
        ["Network error: {}", "Error de red: {}", "Netzwerkfehler: {}", "Erro de rede: {}", "Errore di rete: {}"],
    ),
    (
        "Réponse illisible : {}",
        [
            "Unreadable response: {}",
            "Respuesta ilegible: {}",
            "Unlesbare Antwort: {}",
            "Resposta ilegível: {}",
            "Risposta illeggibile: {}",
        ],
    ),
    (
        "Erreur d'E/S sur {} : {}",
        [
            "I/O error on {}: {}",
            "Error de E/S en {}: {}",
            "E/A-Fehler bei {}: {}",
            "Erro de E/S em {}: {}",
            "Errore di I/O su {}: {}",
        ],
    ),
    (
        "Échec d'écriture des tags : {}",
        [
            "Failed to write tags: {}",
            "No se pudieron escribir las etiquetas: {}",
            "Schreiben der Tags fehlgeschlagen: {}",
            "Falha ao escrever as etiquetas: {}",
            "Scrittura dei tag non riuscita: {}",
        ],
    ),
    (
        "Provider indisponible : {}",
        [
            "Provider unavailable: {}",
            "Proveedor no disponible: {}",
            "Provider nicht verfügbar: {}",
            "Fornecedor indisponível: {}",
            "Provider non disponibile: {}",
        ],
    ),
    (
        "Échec du provider {} : {}",
        [
            "Provider {} failed: {}",
            "El proveedor {} ha fallado: {}",
            "Provider {} fehlgeschlagen: {}",
            "O fornecedor {} falhou: {}",
            "Il provider {} non è riuscito: {}",
        ],
    ),
    (
        "Aucune source pour la piste {} « {} ».",
        [
            "No source for track {} \"{}\".",
            "Ninguna fuente para la pista {} «{}».",
            "Keine Quelle für Titel {} „{}“.",
            "Nenhuma fonte para o título {} «{}».",
            "Nessuna fonte per il brano {} «{}».",
        ],
    ),
    (
        "La commande `{}` a échoué (code {}).",
        [
            "The command `{}` failed (code {}).",
            "El comando `{}` ha fallado (código {}).",
            "Der Befehl `{}` ist fehlgeschlagen (Code {}).",
            "O comando `{}` falhou (código {}).",
            "Il comando `{}` non è riuscito (codice {}).",
        ],
    ),
    (
        "Composant de chemin invalide : {}",
        [
            "Invalid path component: {}",
            "Componente de ruta no válido: {}",
            "Ungültige Pfadkomponente: {}",
            "Componente de caminho inválido: {}",
            "Componente di percorso non valido: {}",
        ],
    ),
    (
        "Opération annulée.",
        [
            "Operation cancelled.",
            "Operación cancelada.",
            "Vorgang abgebrochen.",
            "Operação cancelada.",
            "Operazione annullata.",
        ],
    ),
    // ----- Sélection de la source (Spotify / YouTube) -----
    (
        "Source de la playlist",
        [
            "Playlist source",
            "Origen de la lista",
            "Playlist-Quelle",
            "Origem da playlist",
            "Origine della playlist",
        ],
    ),
    (
        "Collez le lien d'une playlist YouTube pour commencer.",
        [
            "Paste a YouTube playlist link to get started.",
            "Pega un enlace de lista de YouTube para empezar.",
            "Fügen Sie einen YouTube-Playlist-Link ein, um zu beginnen.",
            "Cole um link de playlist do YouTube para começar.",
            "Incolla un link di una playlist YouTube per iniziare.",
        ],
    ),
    (
        "Collez le lien d'une playlist YouTube ci-dessus",
        [
            "Paste a YouTube playlist link above",
            "Pega arriba un enlace de lista de YouTube",
            "Fügen Sie oben einen YouTube-Playlist-Link ein",
            "Cole acima um link de playlist do YouTube",
            "Incolla sopra un link di una playlist YouTube",
        ],
    ),
    (
        "Ex. https://www.youtube.com/playlist?list=… — titres, durées et miniatures récupérés via yt-dlp",
        [
            "E.g. https://www.youtube.com/playlist?list=… — titles, durations and thumbnails fetched via yt-dlp",
            "Ej. https://www.youtube.com/playlist?list=… — títulos, duraciones y miniaturas obtenidos mediante yt-dlp",
            "Z. B. https://www.youtube.com/playlist?list=… — Titel, Dauer und Miniaturen über yt-dlp abgerufen",
            "Ex. https://www.youtube.com/playlist?list=… — títulos, durações e miniaturas obtidos via yt-dlp",
            "Es. https://www.youtube.com/playlist?list=… — titoli, durate e miniature recuperati tramite yt-dlp",
        ],
    ),
    (
        "Ouvrir {}",
        ["Open {}", "Abrir {}", "Öffnen {}", "Abrir {}", "Apri {}"],
    ),
    // --- Spotify Sync (BYO API, lecture seule) ---
    (
        "Connexion Spotify (BYO API)",
        [
            "Spotify connection (BYO API)",
            "Conexión de Spotify (API propia)",
            "Spotify-Verbindung (eigene API)",
            "Conexão do Spotify (API própria)",
            "Connessione Spotify (API propria)",
        ],
    ),
    (
        "Connectez votre propre application Spotify : lecture seule de vos playlists. Aucun téléchargement ne passe par l'API Spotify.",
        [
            "Connect your own Spotify application: read-only access to your playlists. No download goes through the Spotify API.",
            "Conecta tu propia aplicación de Spotify: solo lectura de tus listas. Ninguna descarga pasa por la API de Spotify.",
            "Verbinde deine eigene Spotify-Anwendung: Nur-Lese-Zugriff auf deine Playlists. Kein Download läuft über die Spotify-API.",
            "Conecte seu próprio aplicativo Spotify: somente leitura das suas playlists. Nenhum download passa pela API do Spotify.",
            "Connetti la tua applicazione Spotify: sola lettura delle tue playlist. Nessun download passa tramite l'API di Spotify.",
        ],
    ),
    ("Client ID", ["Client ID", "Client ID", "Client-ID", "Client ID", "Client ID"]),
    (
        "Client Secret (facultatif)",
        [
            "Client Secret (optional)",
            "Client Secret (opcional)",
            "Client Secret (optional)",
            "Client Secret (opcional)",
            "Client Secret (opzionale)",
        ],
    ),
    ("Afficher", ["Show", "Mostrar", "Anzeigen", "Mostrar", "Mostra"]),
    (
        "URI de redirection à déclarer dans le tableau de bord Spotify :",
        [
            "Redirect URI to register in the Spotify dashboard:",
            "URI de redirección que debes registrar en el panel de Spotify:",
            "Redirect-URI, die im Spotify-Dashboard eingetragen werden muss:",
            "URI de redirecionamento a registrar no painel do Spotify:",
            "URI di reindirizzamento da registrare nella dashboard di Spotify:",
        ],
    ),
    ("Copier", ["Copy", "Copiar", "Kopieren", "Copiar", "Copia"]),
    (
        "URI de redirection copiée.",
        [
            "Redirect URI copied.",
            "URI de redirección copiada.",
            "Redirect-URI kopiert.",
            "URI de redirecionamento copiada.",
            "URI di reindirizzamento copiata.",
        ],
    ),
    ("Mini-guide", ["Quick guide", "Guía rápida", "Kurzanleitung", "Guia rápido", "Guida rapida"]),
    (
        "Nom conseillé : TrackWee Sync",
        [
            "Suggested name: TrackWee Sync",
            "Nombre sugerido: TrackWee Sync",
            "Empfohlener Name: TrackWee Sync",
            "Nome sugerido: TrackWee Sync",
            "Nome consigliato: TrackWee Sync",
        ],
    ),
    (
        "Description : Read-only utility to view and compare playlist tracks locally",
        [
            "Description: Read-only utility to view and compare playlist tracks locally",
            "Descripción: Read-only utility to view and compare playlist tracks locally",
            "Beschreibung: Read-only utility to view and compare playlist tracks locally",
            "Descrição: Read-only utility to view and compare playlist tracks locally",
            "Descrizione: Read-only utility to view and compare playlist tracks locally",
        ],
    ),
    (
        "Ajoutez l'URI de redirection ci-dessus dans votre application Spotify, puis autorisez l'accès.",
        [
            "Add the redirect URI above to your Spotify app, then authorize access.",
            "Añade la URI de redirección anterior a tu app de Spotify y luego autoriza el acceso.",
            "Füge die obige Redirect-URI zu deiner Spotify-App hinzu und autorisiere dann den Zugriff.",
            "Adicione o URI de redirecionamento acima ao seu app Spotify e depois autorize o acesso.",
            "Aggiungi l'URI di reindirizzamento sopra alla tua app Spotify, poi autorizza l'accesso.",
        ],
    ),
    ("Se connecter", ["Connect", "Conectar", "Verbinden", "Conectar", "Connetti"]),
    ("Déconnecter", ["Disconnect", "Desconectar", "Trennen", "Desconectar", "Disconnetti"]),
    (
        "Connexion en cours…",
        [
            "Connecting…",
            "Conectando…",
            "Verbindung wird hergestellt…",
            "Conectando…",
            "Connessione in corso…",
        ],
    ),
    ("Connecté", ["Connected", "Conectado", "Verbunden", "Conectado", "Connesso"]),
    (
        "Non connecté",
        ["Not connected", "No conectado", "Nicht verbunden", "Não conectado", "Non connesso"],
    ),
    (
        "Connectez votre compte Spotify depuis les Paramètres pour afficher vos playlists.",
        [
            "Connect your Spotify account from Settings to display your playlists.",
            "Conecta tu cuenta de Spotify desde los Ajustes para mostrar tus listas.",
            "Verbinde dein Spotify-Konto in den Einstellungen, um deine Playlists anzuzeigen.",
            "Conecte sua conta Spotify nas Configurações para exibir suas playlists.",
            "Connetti il tuo account Spotify dalle Impostazioni per mostrare le tue playlist.",
        ],
    ),
    (
        "Ouvrir les Paramètres",
        [
            "Open Settings",
            "Abrir los Ajustes",
            "Einstellungen öffnen",
            "Abrir as Configurações",
            "Apri le Impostazioni",
        ],
    ),
    (
        "Application Spotify bientôt expirée",
        [
            "Spotify application expiring soon",
            "Aplicación de Spotify próxima a expirar",
            "Spotify-Anwendung läuft bald ab",
            "Aplicativo do Spotify perto de expirar",
            "Applicazione Spotify in scadenza",
        ],
    ),
    (
        "Il ne reste que {} jour(s) avant de devoir recréer votre application Spotify (limite de 180 jours).",
        [
            "Only {} day(s) left before you must recreate your Spotify application (180-day limit).",
            "Solo quedan {} día(s) antes de tener que recrear tu aplicación de Spotify (límite de 180 días).",
            "Nur noch {} Tag(e), bevor du deine Spotify-Anwendung neu erstellen musst (Limit von 180 Tagen).",
            "Restam apenas {} dia(s) antes de recriar seu aplicativo Spotify (limite de 180 dias).",
            "Restano solo {} giorno/i prima di dover ricreare la tua applicazione Spotify (limite di 180 giorni).",
        ],
    ),
    (
        "Votre application Spotify a atteint 180 jours : recréez-la, puis reconnectez-vous.",
        [
            "Your Spotify application has reached 180 days: recreate it, then reconnect.",
            "Tu aplicación de Spotify ha alcanzado los 180 días: vuelve a crearla y reconéctate.",
            "Deine Spotify-Anwendung hat 180 Tage erreicht: erstelle sie neu und verbinde dich erneut.",
            "Seu aplicativo Spotify atingiu 180 dias: recrie-o e reconecte-se.",
            "La tua applicazione Spotify ha raggiunto i 180 giorni: ricreala e riconnettiti.",
        ],
    ),
    ("J'ai compris", ["Got it", "Entendido", "Verstanden", "Entendi", "Ho capito"]),
    (
        "Validité de l'application Spotify : {} jour(s) restant(s) sur 180.",
        [
            "Spotify application validity: {} day(s) left out of 180.",
            "Validez de la aplicación de Spotify: {} día(s) restantes de 180.",
            "Gültigkeit der Spotify-Anwendung: {} Tag(e) von 180 verbleibend.",
            "Validade do aplicativo Spotify: {} dia(s) restantes de 180.",
            "Validità dell'applicazione Spotify: {} giorno/i rimanenti su 180.",
        ],
    ),
    (
        "Application Spotify arrivée à expiration : recréez-la, puis reconnectez-vous.",
        [
            "Spotify application has expired: recreate it, then reconnect.",
            "La aplicación de Spotify ha expirado: vuelve a crearla y reconéctate.",
            "Die Spotify-Anwendung ist abgelaufen: erstelle sie neu und verbinde dich erneut.",
            "O aplicativo Spotify expirou: recrie-o e reconecte-se.",
            "L'applicazione Spotify è scaduta: ricreala e riconnettiti.",
        ],
    ),
    (
        "Renseignez un Client ID avant de vous connecter.",
        [
            "Enter a Client ID before connecting.",
            "Introduce un Client ID antes de conectarte.",
            "Gib eine Client-ID ein, bevor du dich verbindest.",
            "Informe um Client ID antes de conectar.",
            "Inserisci un Client ID prima di connetterti.",
        ],
    ),
    (
        "Connexion Spotify réussie.",
        [
            "Spotify connected.",
            "Spotify conectado.",
            "Spotify verbunden.",
            "Spotify conectado.",
            "Spotify connesso.",
        ],
    ),
    (
        "Déconnecté : les jetons locaux ont été supprimés.",
        [
            "Disconnected: local tokens were removed.",
            "Desconectado: se eliminaron los tokens locales.",
            "Getrennt: lokale Tokens wurden entfernt.",
            "Desconectado: os tokens locais foram removidos.",
            "Disconnesso: i token locali sono stati rimossi.",
        ],
    ),
    (
        "Playlists du compte",
        [
            "Account playlists",
            "Listas de la cuenta",
            "Playlists des Kontos",
            "Playlists da conta",
            "Playlist dell'account",
        ],
    ),
    ("Actualiser", ["Refresh", "Actualizar", "Aktualisieren", "Atualizar", "Aggiorna"]),
    (
        "Cliquez sur « Actualiser » pour charger vos playlists Spotify.",
        [
            "Click “Refresh” to load your Spotify playlists.",
            "Haz clic en «Actualizar» para cargar tus listas de Spotify.",
            "Klicke auf „Aktualisieren“, um deine Spotify-Playlists zu laden.",
            "Clique em «Atualizar» para carregar suas playlists do Spotify.",
            "Fai clic su «Aggiorna» per caricare le tue playlist Spotify.",
        ],
    ),
    (
        "Chargement des playlists…",
        [
            "Loading playlists…",
            "Cargando listas…",
            "Playlists werden geladen…",
            "Carregando playlists…",
            "Caricamento delle playlist…",
        ],
    ),
    (
        "Aucune playlist trouvée sur ce compte.",
        [
            "No playlist found on this account.",
            "No se encontró ninguna lista en esta cuenta.",
            "Keine Playlist in diesem Konto gefunden.",
            "Nenhuma playlist encontrada nesta conta.",
            "Nessuna playlist trovata in questo account.",
        ],
    ),
    (
        "PROPRIÉTAIRE",
        ["OWNER", "PROPIETARIO", "INHABER", "PROPRIETÁRIO", "PROPRIETARIO"],
    ),
    ("TITRES", ["TRACKS", "PISTAS", "TITEL", "FAIXAS", "BRANI"]),
    ("EN LOCAL", ["LOCAL", "EN LOCAL", "LOKAL", "LOCAL", "IN LOCALE"]),
    ("PLAYLIST", ["PLAYLIST", "LISTA", "PLAYLIST", "PLAYLIST", "PLAYLIST"]),
    ("Ouvrir", ["Open", "Abrir", "Öffnen", "Abrir", "Apri"]),
    ("Retour", ["Back", "Volver", "Zurück", "Voltar", "Indietro"]),
    ("Télécharger", ["Download", "Descargar", "Herunterladen", "Baixar", "Scarica"]),
    ("Marqueur", ["Marker", "Marcador", "Marker", "Marcador", "Marker"]),
    ("Recalculer", ["Recalculate", "Recalcular", "Neu berechnen", "Recalcular", "Ricalcola"]),
    (
        "Progression Marqueurs",
        [
            "Marker progress",
            "Progreso de marcadores",
            "Marker-Fortschritt",
            "Progresso dos marcadores",
            "Progresso marcatori",
        ],
    ),
    (
        "{} / {} marqués ({}%)",
        [
            "{} / {} marked ({}%)",
            "{} / {} marcados ({}%)",
            "{} / {} markiert ({}%)",
            "{} / {} marcados ({}%)",
            "{} / {} marcati ({}%)",
        ],
    ),
    (
        "Marqueur : {} piste(s) marquée(s).",
        [
            "Marker: {} track(s) marked.",
            "Marcador: {} pista(s) marcada(s).",
            "Marker: {} Titel markiert.",
            "Marcador: {} faixa(s) marcada(s).",
            "Marker: {} brano/i marcato/i.",
        ],
    ),
    (
        "Marqueur : {} piste(s) marquée(s), {} échec(s).",
        [
            "Marker: {} track(s) marked, {} failure(s).",
            "Marcador: {} pista(s) marcada(s), {} fallo(s).",
            "Marker: {} Titel markiert, {} Fehler.",
            "Marcador: {} faixa(s) marcada(s), {} falha(s).",
            "Marker: {} brano/i marcato/i, {} errore/i.",
        ],
    ),
    (
        "Marqueur : {}",
        [
            "Marker: {}",
            "Marcador: {}",
            "Marker: {}",
            "Marcador: {}",
            "Marker: {}",
        ],
    ),
    (
        "Marqueur : traitement interrompu.",
        [
            "Marker: processing interrupted.",
            "Marcador: procesamiento interrumpido.",
            "Marker: Verarbeitung unterbrochen.",
            "Marcador: processamento interrompido.",
            "Marker: elaborazione interrotta.",
        ],
    ),
    (
        "Chargement de la playlist…",
        [
            "Loading playlist…",
            "Cargando la lista…",
            "Playlist wird geladen…",
            "Carregando a playlist…",
            "Caricamento della playlist…",
        ],
    ),
    (
        "Récupération des titres de la playlist…",
        [
            "Fetching playlist tracks…",
            "Obteniendo las pistas de la lista…",
            "Titel der Playlist werden abgerufen…",
            "Obtendo as faixas da playlist…",
            "Recupero dei brani della playlist…",
        ],
    ),
    (
        "{} titre(s), {} déjà marqué(s).",
        [
            "{} track(s), {} already marked.",
            "{} pista(s), {} ya marcada(s).",
            "{} Titel, {} bereits markiert.",
            "{} faixa(s), {} já marcada(s).",
            "{} brano/i, {} già marcato/i.",
        ],
    ),
    (
        "{} titre(s) au total, {} à télécharger.",
        [
            "{} track(s) in total, {} to download.",
            "{} pista(s) en total, {} por descargar.",
            "{} Titel insgesamt, {} zum Herunterladen.",
            "{} faixa(s) no total, {} para baixar.",
            "{} brano/i in totale, {} da scaricare.",
        ],
    ),
    (
        "Aucun titre à télécharger : cette playlist est déjà à jour.",
        [
            "No tracks to download: this playlist is already up to date.",
            "No hay pistas por descargar: esta lista ya está actualizada.",
            "Keine Titel zum Herunterladen: Diese Playlist ist bereits aktuell.",
            "Nenhuma faixa para baixar: esta playlist já está atualizada.",
            "Nessun brano da scaricare: questa playlist è già aggiornata.",
        ],
    ),
    ("Nouveau dossier", ["New folder", "Carpeta nueva", "Neuer Ordner", "Nova pasta", "Nuova cartella"]),
    (
        "Dossier existant",
        ["Existing folder", "Carpeta existente", "Vorhandener Ordner", "Pasta existente", "Cartella esistente"],
    ),
    (
        "Synchronisation en lecture seule — le dossier de chaque playlist est créé ou complété dans votre dossier de sortie.",
        [
            "Read-only sync — each playlist folder is created or completed in your output folder.",
            "Sincronización de solo lectura — la carpeta de cada lista se crea o completa en tu carpeta de salida.",
            "Nur-Lese-Synchronisierung – der Ordner jeder Playlist wird in deinem Ausgabeordner erstellt oder ergänzt.",
            "Sincronização somente leitura — a pasta de cada playlist é criada ou completada na sua pasta de saída.",
            "Sincronizzazione in sola lettura — la cartella di ogni playlist viene creata o completata nella tua cartella di output.",
        ],
    ),
    (
        "Règle de synchronisation : l'état local (nombre et noms de fichiers, complétés par une signature) est comparé à la playlist. Un fichier téléchargé hors du flux géré, ou non reconnu comme déjà présent, peut être re-téléchargé ; les fichiers locaux absents de la playlist restent « Local / Hors sync » et ne sont jamais supprimés automatiquement.",
        [
            "Sync rule: the local state (file count and names, backed by a signature) is compared to the playlist. A file downloaded outside the managed flow, or not recognized as already present, may be downloaded again; local files absent from the playlist stay “Local / Off-sync” and are never deleted automatically.",
            "Regla de sincronización: el estado local (cantidad y nombres de archivos, completados por una firma) se compara con la lista. Un archivo descargado fuera del flujo gestionado, o no reconocido como ya presente, puede volver a descargarse; los archivos locales ausentes de la lista quedan como « Local / Fuera de sinc. » y nunca se eliminan automáticamente.",
            "Synchronisierungsregel: Der lokale Zustand (Anzahl und Namen der Dateien, ergänzt durch eine Signatur) wird mit der Playlist verglichen. Eine außerhalb des verwalteten Ablaufs heruntergeladene oder nicht als bereits vorhanden erkannte Datei kann erneut heruntergeladen werden; lokale Dateien, die nicht in der Playlist sind, bleiben „Lokal / Außerhalb Sync“ und werden nie automatisch gelöscht.",
            "Regra de sincronização: o estado local (quantidade e nomes de ficheiros, completados por uma assinatura) é comparado com a playlist. Um ficheiro descarregado fora do fluxo gerido, ou não reconhecido como já presente, pode ser novamente descarregado; os ficheiros locais ausentes da playlist ficam como « Local / Fora da sinc. » e nunca são eliminados automaticamente.",
            "Regola di sincronizzazione: lo stato locale (quantità e nomi dei file, completati da una firma) viene confrontato con la playlist. Un file scaricato al di fuori del flusso gestito, o non riconosciuto come già presente, può essere riscaricato; i file locali assenti dalla playlist restano « Locale / Fuori sync » e non vengono mai eliminati automaticamente.",
        ],
    ),
    ("Relocaliser", ["Relocate", "Reubicar", "Neu zuordnen", "Relocalizar", "Rilocalizza"]),
    (
        "Dossier introuvable",
        [
            "Folder not found",
            "Carpeta no encontrada",
            "Ordner nicht gefunden",
            "Pasta não encontrada",
            "Cartella non trovata",
        ],
    ),
    (
        "Dossier renommé",
        [
            "Folder renamed",
            "Carpeta renombrada",
            "Ordner umbenannt",
            "Pasta renomeada",
            "Cartella rinominata",
        ],
    ),
    (
        "Le dossier mémorisé est absent (déplacé ou supprimé). La synchronisation automatique est mise en pause par sécurité : aucun fichier n'est re-téléchargé. Relocalisez le dossier pour vérifier ce qui est déjà présent.",
        [
            "The remembered folder is missing (moved or deleted). Automatic sync is paused for safety: no file is re-downloaded. Relocate the folder to check what is already there.",
            "La carpeta recordada no está (movida o eliminada). La sincronización automática está en pausa por seguridad: no se vuelve a descargar ningún archivo. Reubica la carpeta para comprobar lo que ya está presente.",
            "Der gemerkte Ordner fehlt (verschoben oder gelöscht). Die automatische Synchronisierung ist aus Sicherheitsgründen pausiert: Es wird keine Datei erneut heruntergeladen. Ordne den Ordner neu zu, um zu prüfen, was bereits vorhanden ist.",
            "A pasta memorizada está ausente (movida ou eliminada). A sincronização automática está em pausa por segurança: nenhum ficheiro é novamente descarregado. Relocalize a pasta para verificar o que já está presente.",
            "La cartella memorizzata è assente (spostata o eliminata). La sincronizzazione automatica è in pausa per sicurezza: nessun file viene riscaricato. Rilocalizza la cartella per verificare ciò che è già presente.",
        ],
    ),
    (
        "Dossier retrouvé sous un autre nom",
        [
            "Folder found under another name",
            "Carpeta encontrada con otro nombre",
            "Ordner unter anderem Namen gefunden",
            "Pasta encontrada com outro nome",
            "Cartella trovata con un altro nome",
        ],
    ),
    (
        "Le dossier mémorisé a été renommé ; son contenu a été réassocié par sa signature. Aucun fichier n'a été re-téléchargé.",
        [
            "The remembered folder was renamed; its content was re-associated by its signature. No file was re-downloaded.",
            "La carpeta recordada se renombró; su contenido se reasoció por su firma. No se volvió a descargar ningún archivo.",
            "Der gemerkte Ordner wurde umbenannt; sein Inhalt wurde anhand seiner Signatur neu zugeordnet. Es wurde keine Datei erneut heruntergeladen.",
            "A pasta memorizada foi renomeada; o seu conteúdo foi reassociado pela sua assinatura. Nenhum ficheiro foi novamente descarregado.",
            "La cartella memorizzata è stata rinominata; il suo contenuto è stato riassociato tramite la sua firma. Nessun file è stato riscaricato.",
        ],
    ),
    (
        "Dossier introuvable : synchronisation automatique mise en pause.",
        [
            "Folder not found: automatic sync paused.",
            "Carpeta no encontrada: sincronización automática en pausa.",
            "Ordner nicht gefunden: automatische Synchronisierung pausiert.",
            "Pasta não encontrada: sincronização automática em pausa.",
            "Cartella non trovata: sincronizzazione automatica in pausa.",
        ],
    ),
    (
        "Local / Hors sync",
        [
            "Local / Off-sync",
            "Local / Fuera de sinc.",
            "Lokal / Außerhalb Sync",
            "Local / Fora da sinc.",
            "Locale / Fuori sync",
        ],
    ),
    ("Renommé", ["Renamed", "Renombrado", "Umbenannt", "Renomeado", "Rinominato"]),
    (
        "Réparer miniatures",
        [
            "Repair thumbnails",
            "Reparar miniaturas",
            "Miniaturbilder reparieren",
            "Reparar miniaturas",
            "Ripara miniature",
        ],
    ),
    (
        "Toutes les miniatures sont déjà disponibles.",
        [
            "All thumbnails are already available.",
            "Todas las miniaturas ya están disponibles.",
            "Alle Miniaturbilder sind bereits verfügbar.",
            "Todas as miniaturas já estão disponíveis.",
            "Tutte le miniature sono già disponibili.",
        ],
    ),
    (
        "{} miniature(s) en cours de réparation.",
        [
            "{} thumbnail(s) being repaired.",
            "{} miniatura(s) en reparación.",
            "{} Miniaturbild(er) werden repariert.",
            "{} miniatura(s) em reparação.",
            "{} miniatura/e in riparazione.",
        ],
    ),
    (
        "Télécharger les manquants",
        [
            "Download missing tracks",
            "Descargar las pistas faltantes",
            "Fehlende Titel herunterladen",
            "Baixar as faixas faltantes",
            "Scarica i brani mancanti",
        ],
    ),
    (
        "Synchronisation en cours…",
        [
            "Sync in progress…",
            "Sincronización en curso…",
            "Synchronisierung läuft…",
            "Sincronização em andamento…",
            "Sincronizzazione in corso…",
        ],
    ),
    (
        "Sélectionnez au moins une playlist à synchroniser.",
        [
            "Select at least one playlist to sync.",
            "Selecciona al menos una lista para sincronizar.",
            "Wähle mindestens eine Playlist zum Synchronisieren aus.",
            "Selecione pelo menos uma playlist para sincronizar.",
            "Seleziona almeno una playlist da sincronizzare.",
        ],
    ),
    (
        "Toutes les playlists sélectionnées sont déjà à jour.",
        [
            "All selected playlists are already up to date.",
            "Todas las listas seleccionadas ya están actualizadas.",
            "Alle ausgewählten Playlists sind bereits aktuell.",
            "Todas as playlists selecionadas já estão atualizadas.",
            "Tutte le playlist selezionate sono già aggiornate.",
        ],
    ),
    (
        "{} playlist(s) sélectionnée(s)",
        [
            "{} playlist(s) selected",
            "{} lista(s) seleccionada(s)",
            "{} Playlist(s) ausgewählt",
            "{} playlist(s) selecionada(s)",
            "{} playlist selezionata/e",
        ],
    ),
    // --- Accès à la synchronisation (sous « Source de la playlist ») ---
    (
        "Synchronisation Spotify",
        [
            "Spotify sync",
            "Sincronización de Spotify",
            "Spotify-Synchronisierung",
            "Sincronização do Spotify",
            "Sincronizzazione Spotify",
        ],
    ),
    (
        "Synchronisation YouTube",
        [
            "YouTube sync",
            "Sincronización de YouTube",
            "YouTube-Synchronisierung",
            "Sincronização do YouTube",
            "Sincronizzazione YouTube",
        ],
    ),
    (
        "Ouvrir la synchronisation",
        [
            "Open sync",
            "Abrir la sincronización",
            "Synchronisierung öffnen",
            "Abrir a sincronização",
            "Apri la sincronizzazione",
        ],
    ),
    // --- YouTube Sync (playlists sauvegardées par lien) ---
    (
        "Playlists YouTube sauvegardées",
        [
            "Saved YouTube playlists",
            "Listas de YouTube guardadas",
            "Gespeicherte YouTube-Playlists",
            "Playlists do YouTube guardadas",
            "Playlist YouTube salvate",
        ],
    ),
    (
        "Chaque playlist est retenue par son lien : TrackWee la vérifie et associe son dossier local. Ajoutez un lien, ouvrez la playlist, puis activez la synchronisation pour récupérer les nouveautés.",
        [
            "Each playlist is kept by its link: TrackWee checks it and links it to its local folder. Add a link, open the playlist, then enable sync to fetch new tracks.",
            "Cada lista se conserva por su enlace: TrackWee la comprueba y la asocia a su carpeta local. Añade un enlace, abre la lista y luego activa la sincronización para obtener las novedades.",
            "Jede Playlist wird über ihren Link gespeichert: TrackWee prüft sie und verknüpft sie mit ihrem lokalen Ordner. Füge einen Link hinzu, öffne die Playlist und aktiviere dann die Synchronisierung, um Neuerungen zu laden.",
            "Cada playlist é mantida pelo seu link: o TrackWee verifica-a e associa-a à sua pasta local. Adicione um link, abra a playlist e ative a sincronização para obter as novidades.",
            "Ogni playlist è conservata tramite il suo link: TrackWee la verifica e la associa alla sua cartella locale. Aggiungi un link, apri la playlist e poi attiva la sincronizzazione per recuperare le novità.",
        ],
    ),
    (
        "Les playlists synchronisées en arrière-plan sont surlignées : « Désactiver » les retire du menu et de la synchro automatique.",
        [
            "Playlists synced in the background are highlighted: “Disable” removes them from the menu and automatic sync.",
            "Las listas sincronizadas en segundo plano aparecen resaltadas: «Desactivar» las quita del menú y de la sincronización automática.",
            "Im Hintergrund synchronisierte Playlists sind hervorgehoben: „Deaktivieren“ entfernt sie aus dem Menü und der automatischen Synchronisierung.",
            "As playlists sincronizadas em segundo plano estão realçadas: «Desativar» remove-as do menu e da sincronização automática.",
            "Le playlist sincronizzate in background sono evidenziate: «Disattiva» le rimuove dal menu e dalla sincronizzazione automatica.",
        ],
    ),
    (
        "Aucune playlist enregistrée : collez un lien ci-dessus pour commencer.",
        [
            "No playlist saved: paste a link above to get started.",
            "Ninguna lista guardada: pega un enlace arriba para empezar.",
            "Keine Playlist gespeichert: Füge oben einen Link ein, um zu beginnen.",
            "Nenhuma playlist guardada: cole um link acima para começar.",
            "Nessuna playlist salvata: incolla un link qui sopra per iniziare.",
        ],
    ),
    (
        "Playlists YouTube sauvegardées par leur lien : ajoutez un lien, vérifiez, ouvrez puis activez la synchronisation d'arrière-plan.",
        [
            "YouTube playlists saved by their link: add a link, check it, open it, then enable background sync.",
            "Listas de YouTube guardadas por su enlace: añade un enlace, verifícala, ábrela y luego activa la sincronización en segundo plano.",
            "YouTube-Playlists über ihren Link gespeichert: Füge einen Link hinzu, prüfe ihn, öffne ihn und aktiviere dann die Hintergrund-Synchronisierung.",
            "Playlists do YouTube guardadas pelo seu link: adicione um link, verifique-o, abra-o e depois ative a sincronização em segundo plano.",
            "Playlist YouTube salvate tramite il loro link: aggiungi un link, verificalo, aprilo e poi attiva la sincronizzazione in background.",
        ],
    ),
    ("Vérifier", ["Verify", "Verificar", "Überprüfen", "Verificar", "Verifica"]),
    ("Vérification…", ["Checking…", "Comprobando…", "Wird überprüft…", "A verificar…", "Verifica…"]),
    ("Ajouter", ["Add", "Añadir", "Hinzufügen", "Adicionar", "Aggiungi"]),
    ("Retirer", ["Remove", "Quitar", "Entfernen", "Remover", "Rimuovi"]),
    ("Désactiver", ["Disable", "Desactivar", "Deaktivieren", "Desativar", "Disattiva"]),
    (
        "● Synchronisation activée",
        [
            "● Sync enabled",
            "● Sincronización activada",
            "● Synchronisierung aktiviert",
            "● Sincronização ativada",
            "● Sincronizzazione attiva",
        ],
    ),
    (
        "« {} » : synchronisation d'arrière-plan désactivée.",
        [
            "“{}”: background sync disabled.",
            "«{}»: sincronización en segundo plano desactivada.",
            "„{}“: Hintergrund-Synchronisierung deaktiviert.",
            "«{}»: sincronização em segundo plano desativada.",
            "«{}»: sincronizzazione in background disattivata.",
        ],
    ),
    (
        "Lien de playlist YouTube invalide.",
        [
            "Invalid YouTube playlist link.",
            "Enlace de lista de YouTube no válido.",
            "Ungültiger YouTube-Playlist-Link.",
            "Link de playlist do YouTube inválido.",
            "Link playlist YouTube non valido.",
        ],
    ),
    (
        "Cette playlist est déjà enregistrée.",
        [
            "This playlist is already saved.",
            "Esta lista ya está guardada.",
            "Diese Playlist ist bereits gespeichert.",
            "Esta playlist já está guardada.",
            "Questa playlist è già salvata.",
        ],
    ),
    (
        "« {} » retirée de la liste — le dossier local et ses fichiers restent en place.",
        [
            "“{}” removed from the list — the local folder and its files stay in place.",
            "«{}» eliminada de la lista — la carpeta local y sus archivos permanecen en su sitio.",
            "„{}“ aus der Liste entfernt – der lokale Ordner und seine Dateien bleiben bestehen.",
            "«{}» removida da lista — a pasta local e os seus ficheiros permanecem.",
            "«{}» rimossa dall'elenco — la cartella locale e i suoi file restano.",
        ],
    ),
    // ----- Zone de notification / synchronisation en arrière-plan -----
    (
        "Synchroniser",
        ["Sync", "Sincronizar", "Synchronisieren", "Sincronizar", "Sincronizza"],
    ),
    (
        "↻ Synchroniser maintenant",
        [
            "↻ Sync now",
            "↻ Sincronizar ahora",
            "↻ Jetzt synchronisieren",
            "↻ Sincronizar agora",
            "↻ Sincronizza ora",
        ],
    ),
    (
        "↻ Synchroniser toutes les playlists",
        [
            "↻ Sync all playlists",
            "↻ Sincronizar todas las listas",
            "↻ Alle Playlists synchronisieren",
            "↻ Sincronizar todas as playlists",
            "↻ Sincronizza tutte le playlist",
        ],
    ),
    (
        "↻ Actualiser les compteurs",
        [
            "↻ Refresh counters",
            "↻ Actualizar los contadores",
            "↻ Zähler aktualisieren",
            "↻ Atualizar os contadores",
            "↻ Aggiorna i contatori",
        ],
    ),
    (
        "Ouvrir dans TrackWee",
        [
            "Open in TrackWee",
            "Abrir en TrackWee",
            "In TrackWee öffnen",
            "Abrir no TrackWee",
            "Apri in TrackWee",
        ],
    ),
    (
        "Ouvrir TrackWee",
        [
            "Open TrackWee",
            "Abrir TrackWee",
            "TrackWee öffnen",
            "Abrir o TrackWee",
            "Apri TrackWee",
        ],
    ),
    (
        "Quitter TrackWee",
        [
            "Quit TrackWee",
            "Salir de TrackWee",
            "TrackWee beenden",
            "Sair do TrackWee",
            "Esci da TrackWee",
        ],
    ),
    (
        "Aucune playlist synchronisée pour le moment.",
        [
            "No playlist synced yet.",
            "Aún no hay listas sincronizadas.",
            "Noch keine Playlist synchronisiert.",
            "Nenhuma playlist sincronizada por enquanto.",
            "Nessuna playlist sincronizzata per ora.",
        ],
    ),
    (
        "TrackWee continue la synchronisation en arrière-plan.",
        [
            "TrackWee keeps syncing in the background.",
            "TrackWee sigue sincronizando en segundo plano.",
            "TrackWee synchronisiert weiter im Hintergrund.",
            "O TrackWee continua sincronizando em segundo plano.",
            "TrackWee continua a sincronizzare in background.",
        ],
    ),
    (
        "{} : {} titre(s) récupéré(s) en arrière-plan.",
        [
            "{}: {} track(s) fetched in the background.",
            "{}: {} pista(s) descargada(s) en segundo plano.",
            "{}: {} Titel im Hintergrund geladen.",
            "{}: {} faixa(s) obtida(s) em segundo plano.",
            "{}: {} brano/i recuperato/i in background.",
        ],
    ),
    // ----- Contrôle de version (GitHub Releases) -----
    (
        "Nouvelle version disponible",
        [
            "New version available",
            "Nueva versión disponible",
            "Neue Version verfügbar",
            "Nova versão disponível",
            "Nuova versione disponibile",
        ],
    ),
    (
        "TrackWee {} est disponible sur GitHub.",
        [
            "TrackWee {} is available on GitHub.",
            "TrackWee {} está disponible en GitHub.",
            "TrackWee {} ist auf GitHub verfügbar.",
            "TrackWee {} está disponível no GitHub.",
            "TrackWee {} è disponibile su GitHub.",
        ],
    ),
    (
        "Télécharger la v{}",
        [
            "Download v{}",
            "Descargar la v{}",
            "v{} herunterladen",
            "Baixar a v{}",
            "Scarica la v{}",
        ],
    ),
    (
        "Ignorer",
        ["Dismiss", "Ignorar", "Ignorieren", "Ignorar", "Ignora"],
    ),
    (
        "Pensez à supprimer l'ancienne version (.exe ou TrackWee.app) après l'installation.",
        [
            "Remember to delete the old version (.exe or TrackWee.app) after installing.",
            "Recuerda eliminar la versión anterior (.exe o TrackWee.app) tras la instalación.",
            "Denken Sie daran, die alte Version (.exe oder TrackWee.app) nach der Installation zu löschen.",
            "Lembre-se de excluir a versão antiga (.exe ou TrackWee.app) após a instalação.",
            "Ricorda di eliminare la versione precedente (.exe o TrackWee.app) dopo l'installazione.",
        ],
    ),
    (
        "Voir la release",
        [
            "View the release",
            "Ver la versión",
            "Release ansehen",
            "Ver a versão",
            "Vedi la release",
        ],
    ),
    (
        "Voir la release {}",
        [
            "View release {}",
            "Ver la versión {}",
            "Release {} ansehen",
            "Ver a versão {}",
            "Vedi la release {}",
        ],
    ),
];

/// Index construit au premier appel (une seule allocation pour tout le binaire).
static INDEX: OnceLock<HashMap<&'static str, [&'static str; 5]>> = OnceLock::new();

/// Langue courante, stockée sous forme d'index dans [`Lang::ALL`].
///
/// La valeur initiale est le français : la langue source sert de repli tant que
/// `main` n'a pas appelé [`set_lang`].
static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Change la langue de l'interface ; effet immédiat (au prochain rendu).
pub fn set_lang(lang: Lang) {
    let index = Lang::ALL.iter().position(|candidate| *candidate == lang);
    CURRENT.store(index.unwrap_or(0) as u8, Ordering::Relaxed);
}

/// Langue courante de l'interface.
pub fn current_lang() -> Lang {
    Lang::ALL
        .get(CURRENT.load(Ordering::Relaxed) as usize)
        .copied()
        .unwrap_or(Lang::Fr)
}

/// Traduit une chaîne source française dans la langue courante.
///
/// Une chaîne absente de [`TABLE`] est renvoyée telle quelle.
pub fn tr(source: &'static str) -> &'static str {
    let Some(column) = current_lang().column() else {
        return source;
    };
    index()
        .get(source)
        .map_or(source, |entry| entry[column])
}

/// Traduit un gabarit (`{}`) puis interpole les arguments dans l'ordre.
///
/// Même principe que `format!`, mais le gabarit peut être traduit à
/// l'exécution : `format!` exige un littéral, ce que [`tr`] n'est pas.
pub fn tr_fmt(template: &'static str, args: &[&dyn std::fmt::Display]) -> String {
    use std::fmt::Write;

    let translated = tr(template);
    let mut out = String::with_capacity(translated.len() + 8 * args.len());
    let mut parts = translated.split("{}");
    if let Some(head) = parts.next() {
        out.push_str(head);
    }
    for arg in args {
        match parts.next() {
            Some(tail) => {
                let _ = write!(out, "{arg}{tail}");
            }
            None => break,
        }
    }
    out
}

fn index() -> &'static HashMap<&'static str, [&'static str; 5]> {
    INDEX.get_or_init(|| TABLE.iter().copied().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_codes_map_to_languages() {
        assert_eq!(Lang::from_locale("fr-FR"), Some(Lang::Fr));
        assert_eq!(Lang::from_locale("pt_BR.UTF-8"), Some(Lang::Pt));
        assert_eq!(Lang::from_locale("xx"), None);
    }

    #[test]
    fn table_sources_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for (source, _) in TABLE {
            assert!(seen.insert(*source), "source dupliquée dans TABLE : {source}");
        }
    }

    #[test]
    fn any_language_returns_a_human_label() {
        for lang in Lang::ALL {
            assert!(!lang.label().is_empty());
        }
    }

    #[test]
    fn template_placeholders_are_preserved_in_every_language() {
        // Un gabarit doit conserver autant de `{}` dans chaque colonne que dans
        // la source : sinon `tr_fmt` perdrait un argument.
        for (source, columns) in TABLE {
            let expected = source.matches("{}").count();
            for column in columns {
                assert_eq!(
                    column.matches("{}").count(),
                    expected,
                    "gabarit incohérent pour « {source} » : {column}"
                );
            }
        }
    }

    #[test]
    fn tr_fmt_interpolates_in_order() {
        set_lang(Lang::Fr);
        assert_eq!(tr_fmt("{} / {} terminés", &[&3, &5]), "3 / 5 terminés");
    }
}
