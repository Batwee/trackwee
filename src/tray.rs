//! Icône de zone de notification (barre de menus macOS, zone de notification
//! Windows).
//!
//! La fenêtre peut être fermée sans interrompre le programme : l'application
//! reste active en arrière-plan et poursuit la synchronisation des playlists.
//! Le menu de l'icône affiche, pour chaque playlist, le nombre de titres
//! présents sur le nombre de titres attendus (`Nom  5/5`) et propose une roue
//! de synchronisation manuelle. Il permet aussi de réafficher la fenêtre — sur
//! l'onglet « Spotify Sync » — ou de quitter réellement.
//!
//! Seul un jeu de dépendances restreint à macOS/Windows est utilisé : le module
//! n'est compilé que sur ces plateformes (voir `main.rs`).

use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};

use eframe::egui;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::i18n::{tr, tr_fmt};

/// Action demandée depuis le menu de la zone de notification.
#[derive(Debug, Clone)]
pub enum TrayCommand {
    /// Réafficher la fenêtre, positionnée sur l'onglet « Spotify Sync ».
    Show,
    /// Quitter réellement l'application.
    Quit,
    /// Ouvrir une playlist du compte (identifiant Spotify) dans l'application.
    OpenPlaylist(String),
    /// Synchroniser une playlist précise (télécharger les titres manquants).
    SyncPlaylist(String),
    /// Synchroniser toutes les playlists connues.
    SyncAll,
    /// Recharger les compteurs des playlists.
    Refresh,
    /// Ouvrir le dépôt GitHub pour y télécharger la nouvelle version.
    ViewRelease,
}

/// Identifiant (Spotify) et compteurs d'une playlist affichée dans le menu.
pub struct TrayPlaylist {
    pub id: String,
    pub name: String,
    /// Fichiers déjà présents localement.
    pub local: usize,
    /// Nombre total de titres de la playlist.
    pub total: usize,
}

/// Préfixes d'identifiants de menu : `tw.sync:<id>` route vers une playlist.
const ID_SHOW: &str = "tw.show";
const ID_QUIT: &str = "tw.quit";
const ID_SYNC_ALL: &str = "tw.sync-all";
const ID_REFRESH: &str = "tw.refresh";
const ID_RELEASE: &str = "tw.release";
const PREFIX_OPEN: &str = "tw.open:";
const PREFIX_SYNC: &str = "tw.sync:";

/// Enveloppe rendant l'icône stockable dans un `static`.
///
/// `TrayIcon` n'est pas `Send` (il encapsule un `Rc` vers l'implémentation
/// native), alors que le gestionnaire d'événements du menu — qui doit pouvoir
/// arrêter le programme — l'est. L'enveloppe autorise ce partage : l'accès
/// reste exclusif (protégé par un `Mutex`) et n'a lieu que sur le fil principal,
/// celui qui a créé la fenêtre cachée du tray.
struct SharedTray(TrayIcon);
unsafe impl Send for SharedTray {}

/// Icône courante de la zone de notification (une seule par processus).
static TRAY_ICON: Mutex<Option<SharedTray>> = Mutex::new(None);

/// Retire l'icône de la zone de notification et la détruit.
///
/// Le `Drop` de `TrayIcon` envoie `NIM_DELETE` puis détruit la fenêtre cachée.
fn remove_icon() {
    drop(TRAY_ICON.lock().unwrap().take());
}

/// Icône de zone de notification et son menu.
pub struct Tray {
    receiver: Receiver<TrayCommand>,
}

impl Tray {
    /// Crée l'icône et branche le gestionnaire d'événements du menu.
    ///
    /// Doit être appelée sur le fil principal (contrainte macOS). Renvoie
    /// `None` si l'icône ne peut pas être affichée : l'application continue
    /// alors normalement, sans arrière-plan.
    pub fn new(ctx: egui::Context) -> Option<Self> {
        let (sender, receiver) = channel::<TrayCommand>();

        // Un seul gestionnaire d'événements pour tout le processus : il traduit
        // l'identifiant du menu en commande et réveille l'interface.
        let handler_sender = sender.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            // Windows : la fenêtre peut être fermée (croix) tout en laissant le
            // programme tourner en arrière-plan. eframe n'appelle alors plus
            // `update()`, donc la commande déposée dans le canal ne serait
            // jamais lue et « Quitter » resterait sans effet. Le menu étant
            // dépilé sur le fil principal, on arrête ici même le processus.
            #[cfg(target_os = "windows")]
            if event.id.0.as_str() == ID_QUIT {
                remove_icon();
                std::process::exit(0);
            }
            if let Some(command) = command_for(&event.id) {
                let _ = handler_sender.send(command);
            }
            ctx.request_repaint();
        })));

        let icon = load_icon()?;
        let menu = build_menu(&[], false, None);
        let builder = TrayIconBuilder::new()
            .with_tooltip("TrackWee")
            .with_menu(Box::new(menu));
        // macOS : icône « template » (rendue à partir du canal alpha seul), le
        // système la recolore en gris clair/foncé comme les autres applications.
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon);
        // Windows : icône couleur telle quelle.
        #[cfg(target_os = "windows")]
        let builder = builder.with_icon(icon);
        *TRAY_ICON.lock().unwrap() = Some(SharedTray(builder.build().ok()?));

        Some(Self { receiver })
    }

    /// Remplace le menu (compteurs et état de synchronisation à jour).
    ///
    /// `release` porte la version publiée plus récente que celle de
    /// l'application, si elle est connue : elle apparaît alors à côté de
    /// l'entrée « Voir la release » à titre d'indicateur.
    pub fn update_menu(&self, playlists: &[TrayPlaylist], syncing: bool, release: Option<&str>) {
        if let Some(shared) = TRAY_ICON.lock().unwrap().as_ref() {
            shared
                .0
                .set_menu(Some(Box::new(build_menu(playlists, syncing, release))));
        }
    }

    /// Dépile la prochaine action demandée depuis le menu.
    pub fn poll(&self) -> Option<TrayCommand> {
        self.receiver.try_recv().ok()
    }

    /// Retire immédiatement l'icône de la zone de notification.
    ///
    /// À appeler avant l'arrêt du programme : sur Windows le retrait doit se
    /// faire pendant que la boucle de messages est encore active, sinon une
    /// icône « fantôme » peut subsister.
    pub fn remove(&mut self) {
        // Masque d'abord l'icône (état « caché ») : certaines versions de la
        // barre des tâches ignorent une suppression directe et laissent la
        // vignette visible jusqu'au survol de la zone.
        #[cfg(target_os = "windows")]
        if let Some(shared) = TRAY_ICON.lock().unwrap().as_ref() {
            let _ = shared.0.set_visible(false);
        }
        remove_icon();
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        remove_icon();
    }
}

/// Traduit un identifiant de menu en commande.
fn command_for(id: &MenuId) -> Option<TrayCommand> {
    let id = id.0.as_str();
    match id {
        ID_SHOW => Some(TrayCommand::Show),
        ID_QUIT => Some(TrayCommand::Quit),
        ID_SYNC_ALL => Some(TrayCommand::SyncAll),
        ID_REFRESH => Some(TrayCommand::Refresh),
        ID_RELEASE => Some(TrayCommand::ViewRelease),
        _ => {
            if let Some(rest) = id.strip_prefix(PREFIX_SYNC) {
                Some(TrayCommand::SyncPlaylist(rest.to_string()))
            } else if let Some(rest) = id.strip_prefix(PREFIX_OPEN) {
                Some(TrayCommand::OpenPlaylist(rest.to_string()))
            } else {
                None
            }
        }
    }
}

/// Construit le menu natif : une entrée par playlist, puis les actions globales.
///
/// `release` (facultatif) affiche la version publiée plus récente à côté de
/// l'entrée « Voir la release » ; l'icône elle-même n'est jamais modifiée.
fn build_menu(playlists: &[TrayPlaylist], syncing: bool, release: Option<&str>) -> Menu {
    let menu = Menu::new();

    if playlists.is_empty() {
        let empty = MenuItem::with_id(
            MenuId::new("tw.empty"),
            tr("Aucune playlist synchronisée pour le moment."),
            false,
            None,
        );
        let _ = menu.append(&empty);
    } else {
        for playlist in playlists {
            // Le sous-menu porte le nom et le compteur (ex. « Chill  5/5 ») ;
            // la roue de synchronisation manuelle est à l'intérieur.
            let title = format!("{}  {}/{}", playlist.name, playlist.local, playlist.total);
            let submenu = Submenu::new(&title, true);
            let sync = MenuItem::with_id(
                MenuId::new(format!("{PREFIX_SYNC}{}", playlist.id)),
                tr("↻ Synchroniser maintenant"),
                !syncing,
                None,
            );
            let open = MenuItem::with_id(
                MenuId::new(format!("{PREFIX_OPEN}{}", playlist.id)),
                tr("Ouvrir dans TrackWee"),
                true,
                None,
            );
            let _ = submenu.append(&sync);
            let _ = submenu.append(&open);
            let _ = menu.append(&submenu);
        }
    }

    let _ = menu.append(&PredefinedMenuItem::separator());
    let sync_all = MenuItem::with_id(
        MenuId::new(ID_SYNC_ALL),
        tr("↻ Synchroniser toutes les playlists"),
        !syncing && !playlists.is_empty(),
        None,
    );
    let refresh = MenuItem::with_id(
        MenuId::new(ID_REFRESH),
        tr("↻ Actualiser les compteurs"),
        !syncing,
        None,
    );
    let show = MenuItem::with_id(MenuId::new(ID_SHOW), tr("Ouvrir TrackWee"), true, None);
    let quit = MenuItem::with_id(MenuId::new(ID_QUIT), tr("Quitter TrackWee"), true, None);
    // Indicateur/action « Voir la release » : le libellé mentionne la version
    // publiée si elle est plus récente que celle de l'application.
    let release_label = match release {
        Some(version) => tr_fmt("Voir la release {}", &[&version]),
        None => tr("Voir la release").to_string(),
    };
    let release_item = MenuItem::with_id(MenuId::new(ID_RELEASE), release_label, true, None);
    let _ = menu.append(&sync_all);
    let _ = menu.append(&refresh);
    let _ = menu.append(&release_item);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&show);
    let _ = menu.append(&quit);

    menu
}

/// Décode l'icône embarquée pour la zone de notification.
///
/// macOS : version « mini » monochrome (rendue en template, recolorée par le
/// système). Windows : icône couleur.
fn load_icon() -> Option<Icon> {
    #[cfg(target_os = "macos")]
    const PNG: &[u8] = include_bytes!("../assets/tray-icon-macos.png");
    #[cfg(target_os = "windows")]
    const PNG: &[u8] = include_bytes!("../assets/tray-icon.png");
    decode_png(PNG)
}

/// Convertit un PNG (RGBA, RGB ou niveaux de gris) en icône.
fn decode_png(png_bytes: &[u8]) -> Option<Icon> {
    let mut reader = png::Decoder::new(png_bytes).read_info().ok()?;
    let mut buffer = vec![0_u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).ok()?;
    let data = &buffer[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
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
    Icon::from_rgba(rgba, info.width, info.height).ok()
}
