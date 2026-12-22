//! Widget Zabbix always-on.
//!
//! Deux backends selon la plateforme :
//! - Linux : surface wlr-layer-shell (COSMIC / wlroots), overlay sur tous les
//!   workspaces, via `iced_layershell`.
//! - Autres (Windows, macOS) : fenêtre iced classique sans décoration, toujours
//!   au-dessus (`Level::AlwaysOnTop`). Pas d'overlay multi-bureaux.
//!
//! Le reste (état, logique, vue, API Zabbix, config) est partagé.

// Windows release : pas de console noire a cote du widget.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod config;
#[cfg(any(not(target_os = "linux"), test))]
mod icon_render;
mod zabbix;

use std::collections::HashSet;
use std::time::{Duration, Instant};

use iced::widget::{
    button, checkbox, column, container, mouse_area, radio, row, scrollable, text, text_input,
    Column, Space,
};
use iced::{Color, Element, Length, Subscription, Task as Command, Theme};

use config::Config;
use zabbix::Problem;

/// Cadence du tick interne ; permet un premier chargement quasi immediat.
const TICK_SECS: u64 = 2;
/// Nom applicatif (namespace layer-shell / titre fenetre).
const APP_TITLE: &str = "zabbix-widget";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Lance comme une appli (menu, autostart) : une seule instance a la fois,
    // un second lancement sort sans bruit.
    let Some(_lock) = single_instance() else {
        eprintln!("{APP_TITLE} est deja lance");
        return Ok(());
    };
    run_app()?;
    Ok(())
}

/// Verrou d'instance unique : fichier verrouille pendant toute la vie du
/// processus (le systeme le libere meme apres un plantage). `None` si une autre
/// instance le detient.
fn single_instance() -> Option<std::fs::File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = dir.join("zabbix-widget.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .ok()?;
    match file.try_lock() {
        Ok(()) => Some(file),
        Err(std::fs::TryLockError::WouldBlock) => None,
        // Verrou indisponible (systeme de fichiers exotique) : on lance quand meme.
        Err(_) => Some(file),
    }
}

// ============================ Backend Linux ============================

// La surface couvre TOUT l'ecran et reste transparente. Le panneau (pastille ou
// liste) y est dessine a sa position, et seule sa zone capte les clics (region
// d'entree) : ailleurs, les clics passent au dock et aux fenetres.
// La surface ne bouge jamais : le glisser-deposer ne fait que redessiner le
// panneau sous le curseur, dans les deux axes, sans course avec le compositeur
// (deplacer la surface en direct l'avait envoyee hors ecran). La taille de
// l'ecran est aussi connue, d'ou le sens de depli.

#[cfg(target_os = "linux")]
fn run_app() -> Result<(), Box<dyn std::error::Error>> {
    use iced_layershell::application;
    use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer};
    use iced_layershell::settings::{LayerShellSettings, Settings};

    let cfg = Config::load_or_create();
    let anchor = Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right;
    // -1 : ignore les zones reservees (panneaux, docks), la surface couvre
    // l'ecran entier. 0 : elle se limite a la zone libre.
    let exclusive_zone = if cfg.ignore_exclusive_zones { -1 } else { 0 };

    application(
        move || initial_state(cfg.clone()),
        || APP_TITLE.to_string(),
        update,
        view,
    )
    .style(style)
    .subscription(subscription)
    .settings(Settings {
        layer_settings: LayerShellSettings {
            // 0 x 0 + ancrage aux quatre bords : la surface prend tout l'ecran.
            size: Some((0, 0)),
            exclusive_zone,
            anchor,
            margin: (0, 0, 0, 0),
            layer: Layer::Top,
            // OnDemand : prend le clavier seulement au clic (saisie des reglages),
            // sans voler le focus passivement.
            keyboard_interactivity: KeyboardInteractivity::OnDemand,
            ..Default::default()
        },
        ..Default::default()
    })
    .run()?;
    Ok(())
}

/// Mappe la region de clic vers l'action layer-shell ; le reste part dans `update`.
#[cfg(target_os = "linux")]
impl TryInto<iced_layershell::actions::LayerShellCustomActionWithId> for Message {
    type Error = Self;
    fn try_into(
        self,
    ) -> Result<iced_layershell::actions::LayerShellCustomActionWithId, Self::Error> {
        use iced_layershell::actions::{LayerShellCustomAction, LayerShellCustomActionWithId};
        match self {
            Message::SetInputRegion((x, y, w, h)) => Ok(LayerShellCustomActionWithId::new(
                None,
                LayerShellCustomAction::SetInputRegion(
                    iced_layershell::actions::ActionCallback::new(move |region| {
                        // La region est reutilisee d'un appel a l'autre : on la
                        // vide largement avant d'ajouter le rectangle du panneau.
                        region.subtract(0, 0, 100_000, 100_000);
                        region.add(x, y, w, h);
                    }),
                ),
            )),
            other => Err(other),
        }
    }
}

#[cfg(target_os = "linux")]
fn subscription(state: &State) -> Subscription<Message> {
    Subscription::batch(common_subscriptions(state))
}

/// Debut de deplacement (Linux) : rien a demander au compositeur.
#[cfg(target_os = "linux")]
fn drag_move(_state: &mut State) -> Command<Message> {
    Command::none()
}

/// Deplacement en direct (Linux) : le panneau suit le curseur, borne a l'ecran.
#[cfg(target_os = "linux")]
fn drag_live(state: &mut State, d: Drag, dx: f32, dy: f32) {
    let mut m = dropped_margin(d.origin_margin, state.config.anchor, dx);
    m.0 = (d.origin_margin.0 as f32 + dy).round() as i32;
    let (w, h) = (state.surface_w, state.surface_h);
    if h > 0.0 {
        m.0 = m.0.clamp(
            0,
            (h - state.config.collapsed_size.1 as f32).max(0.0) as i32,
        );
    }
    if w > 0.0 {
        let max_side = (w - panel_width(state) as f32).max(0.0) as i32;
        m.1 = m.1.clamp(0, max_side);
        m.3 = m.3.clamp(0, max_side);
    }
    state.config.margin = m;
}

/// Depot (Linux) : la position est deja appliquee, il reste a l'enregistrer.
#[cfg(target_os = "linux")]
fn drag_drop(state: &mut State, _d: Drag) -> Command<Message> {
    state.config.margin = config::sane_margin(state.config.margin);
    if let Err(e) = state.config.save() {
        state.error = Some(format!("sauvegarde config : {e}"));
    }
    Command::none()
}

/// Region de clic = rectangle du panneau, envoyee seulement si elle a change
/// (chaque envoi provoque un commit de la surface).
#[cfg(target_os = "linux")]
fn sync_input_region(state: &mut State) -> Command<Message> {
    let (top, h) = panel_rect(state);
    let x = panel_x(state);
    let w = panel_width(state);
    let rect = (
        x.round() as i32,
        top.round() as i32,
        w as i32,
        h.round() as i32,
    );
    if state.last_region == Some(rect) {
        return Command::none();
    }
    state.last_region = Some(rect);
    Command::done(Message::SetInputRegion(rect))
}

/// Deplie (Linux) : choisit le sens selon la moitie d'ecran de la pastille.
#[cfg(target_os = "linux")]
fn expand_cmd(state: &mut State, _size: (u32, u32)) -> Command<Message> {
    let (wc, hc) = state.config.collapsed_size;
    let center_y = state.config.margin.0 as f32 + hc as f32 / 2.0;
    let center_x = pill_x(state) + wc as f32 / 2.0;
    // Vers le centre de l'ecran : en bas vers le haut, a droite vers la gauche.
    state.expand_up = state.surface_h > 0.0 && center_y > state.surface_h / 2.0;
    state.expand_left = state.surface_w > 0.0 && center_x > state.surface_w / 2.0;
    Command::none()
}

#[cfg(target_os = "linux")]
fn collapse_cmd(state: &mut State, _size: (u32, u32)) -> Command<Message> {
    state.expand_up = false;
    Command::none()
}

/// Place le panneau a sa position dans la surface plein ecran.
#[cfg(target_os = "linux")]
fn place<'a>(state: &State, content: Element<'a, Message>) -> Element<'a, Message> {
    let (top, h) = panel_rect(state);
    let x = panel_x(state);
    let w = panel_width(state) as f32;
    let layout = column![
        Space::new().height(Length::Fixed(top)),
        row![
            Space::new().width(Length::Fixed(x)),
            container(content)
                .width(Length::Fixed(w))
                .height(Length::Fixed(h)),
        ],
    ];
    // iced_layershell n'emet pas `Resized` a la creation de la surface : le
    // capteur fournit la taille reelle (donc celle de l'ecran) des le 1er rendu.
    iced::widget::sensor(container(layout).width(Length::Fill).height(Length::Fill))
        .on_show(|size| Message::SurfaceResized((size.width, size.height)))
        .on_resize(|size| Message::SurfaceResized((size.width, size.height)))
        .into()
}

// ========================== Backend non-Linux ==========================

#[cfg(not(target_os = "linux"))]
fn run_app() -> Result<(), Box<dyn std::error::Error>> {
    use iced::window;

    let cfg = Config::load_or_create();
    let (w, h) = cfg.collapsed_size;
    let position = match cfg.window_position {
        Some((x, y)) => window::Position::Specific(iced::Point::new(x as f32, y as f32)),
        None => window::Position::default(),
    };

    iced::application(move || initial_state(cfg.clone()), update, view)
        .title(|_: &State| APP_TITLE.to_string())
        .style(style)
        .subscription(subscription)
        .window(window::Settings {
            size: iced::Size::new(w as f32, h as f32),
            position,
            decorations: false,
            transparent: true,
            resizable: false,
            level: window::Level::AlwaysOnTop,
        icon: window_icon(),
            ..Default::default()
        })
        .run()?;
    Ok(())
}

/// Icône de la fenêtre (barre des tâches, Alt+Tab).
#[cfg(not(target_os = "linux"))]
fn window_icon() -> Option<iced::window::Icon> {
    iced::window::icon::from_rgba(icon_render::render(64), 64, 64).ok()
}

/// Réduit la fenêtre dans la barre des tâches (un clic sur son icône la rouvre).
#[cfg(not(target_os = "linux"))]
fn minimize_cmd(state: &State) -> Command<Message> {
    match state.window_id {
        Some(id) => iced::window::minimize(id, true),
        None => Command::none(),
    }
}

#[cfg(not(target_os = "linux"))]
fn subscription(state: &State) -> Subscription<Message> {
    let mut subs = common_subscriptions(state);
    subs.push(iced::window::open_events().map(Message::WindowOpened));
    Subscription::batch(subs)
}

/// Deplie (hors Linux) : la fenetre grandit vers le centre de l'ecran (en bas
/// vers le haut, a droite vers la gauche) et reste dans l'ecran.
#[cfg(not(target_os = "linux"))]
fn expand_cmd(state: &mut State, size: (u32, u32)) -> Command<Message> {
    let Some(id) = state.window_id else {
        return Command::none();
    };
    let resize = iced::window::resize(id, iced::Size::new(size.0 as f32, size.1 as f32));
    let (Some((x, y)), Some((mw, mh))) = (state.config.window_position, state.monitor) else {
        return resize;
    };
    let (x, y) = (x as f32, y as f32);
    let (wc, hc) = (
        state.config.collapsed_size.0 as f32,
        state.config.collapsed_size.1 as f32,
    );
    let (we, he) = (size.0 as f32, size.1 as f32);
    let mut nx = if x + wc / 2.0 > mw / 2.0 {
        x + wc - we
    } else {
        x
    };
    let mut ny = if y + hc / 2.0 > mh / 2.0 {
        y + hc - he
    } else {
        y
    };
    nx = nx.clamp(0.0, (mw - we).max(0.0));
    ny = ny.clamp(0.0, (mh - he).max(0.0));
    state.shift = (x - nx, y - ny);
    if state.shift == (0.0, 0.0) {
        return resize;
    }
    Command::batch([iced::window::move_to(id, iced::Point::new(nx, ny)), resize])
}

/// Replie (hors Linux) : retaille et revient a la place de la pastille.
#[cfg(not(target_os = "linux"))]
fn collapse_cmd(state: &mut State, size: (u32, u32)) -> Command<Message> {
    let Some(id) = state.window_id else {
        return Command::none();
    };
    let resize = iced::window::resize(id, iced::Size::new(size.0 as f32, size.1 as f32));
    let shift = std::mem::take(&mut state.shift);
    match state.config.window_position {
        Some((x, y)) if shift != (0.0, 0.0) => Command::batch([
            resize,
            iced::window::move_to(id, iced::Point::new(x as f32, y as f32)),
        ]),
        _ => resize,
    }
}

/// Deplacement (hors Linux) : on passe la main au deplacement natif de la
/// fenetre ; la nouvelle position arrive ensuite via `WindowMoved`.
#[cfg(not(target_os = "linux"))]
fn drag_move(state: &mut State) -> Command<Message> {
    // Le systeme gere le relachement : on ne le recevra pas.
    state.drag = None;
    match state.window_id {
        Some(id) => iced::window::drag(id),
        None => Command::none(),
    }
}

/// Depot (hors Linux) : rien a faire, la position arrive via `WindowMoved`.
#[cfg(not(target_os = "linux"))]
fn drag_drop(_state: &mut State, _d: Drag) -> Command<Message> {
    Command::none()
}

// ============================= Partagé =============================

/// Etat de depart : palette fixee d'emblee quand le choix est explicite (le
/// mode du systeme, lui, est demande au premier tick).
fn initial_state(config: Config) -> State {
    DARK.store(
        resolve_dark(config.theme, iced::theme::Mode::None),
        std::sync::atomic::Ordering::Relaxed,
    );
    State {
        collapsed: true,
        config,
        ..State::default()
    }
}

#[derive(Default)]
struct State {
    problems: Vec<Problem>,
    error: Option<String>,
    fetching: bool,
    last_fetch: Option<Instant>,
    collapsed: bool,
    /// eventids connus au cycle precedent, pour detecter les nouveaux.
    known: HashSet<String>,
    /// true une fois le premier chargement reussi effectue (pas de son avant).
    seeded: bool,
    config: Config,
    settings_open: bool,
    draft: SettingsDraft,
    /// Horodatage de la derniere copie (pour l'indicateur "copie").
    copied_at: Option<Instant>,
    /// Identifiant de la fenetre (backend non-Linux uniquement).
    window_id: Option<iced::window::Id>,
    /// Derniere position connue du curseur (coordonnees locales a la surface).
    cursor: (f32, f32),
    /// Glisser-deposer en cours.
    drag: Option<Drag>,
    /// Position de fenetre modifiee, a enregistrer (hors Linux, anti-rafale).
    position_dirty_at: Option<Instant>,
    /// Le mode du systeme a deja ete demande (l'etat initial n'est pas diffuse).
    theme_asked: bool,
    /// Dernier mode clair/sombre annonce par le systeme.
    system_mode: iced::theme::Mode,
    /// Nouveaux problemes apparus pendant que le widget etait replie, pas
    /// encore vus : la pastille clignote tant que l'ensemble n'est pas vide.
    unseen: HashSet<String>,
    /// Phase du clignotement.
    blink_on: bool,
    /// Taille de la surface layer-shell plein ecran (Linux), connue apres le
    /// premier configure.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    surface_w: f32,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    surface_h: f32,
    /// Derniere region de clic envoyee au compositeur (Linux).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    last_region: Option<(i32, i32, i32, i32)>,
    /// Depli vers le haut en cours (Linux).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    expand_up: bool,
    /// Depli vers la gauche en cours (Linux).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    expand_left: bool,
    /// Taille de l'ecran de la fenetre (hors Linux).
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    monitor: Option<(f32, f32)>,
    /// Decalage (x, y) applique a la fenetre au depli (hors Linux).
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    shift: (f32, f32),
}

/// Abonnements communs : tick, pointeur, et clignotement si necessaire.
fn common_subscriptions(state: &State) -> Vec<Subscription<Message>> {
    let mut subs = vec![
        iced::time::every(Duration::from_secs(TICK_SECS)).map(|_| Message::Tick),
        iced::event::listen_with(pointer_events),
        iced::system::theme_changes().map(Message::SystemTheme),
    ];
    if state.collapsed && !state.unseen.is_empty() {
        subs.push(iced::time::every(Duration::from_millis(500)).map(|_| Message::Blink));
    }
    subs
}

/// Largeur du panneau affiche (Linux : largeur de la region de clic).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn panel_width(state: &State) -> u32 {
    if state.collapsed {
        state.config.collapsed_size.0
    } else {
        state.config.expanded_size.0
    }
}

/// Abscisse du panneau (Linux) : ecart au bord gauche, ou au bord droit selon
/// l'accroche (le panneau deplie s'etend alors vers la gauche). Borne a l'ecran.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn panel_x(state: &State) -> f32 {
    let wc = state.config.collapsed_size.0 as f32;
    let w = panel_width(state) as f32;
    let sw = state.surface_w;
    let pill = pill_x(state);
    let x = if !state.collapsed && state.expand_left {
        pill + wc - w
    } else {
        pill
    };
    if sw > 0.0 {
        x.clamp(0.0, (sw - w).max(0.0))
    } else {
        x.max(0.0)
    }
}

/// Abscisse de la pastille repliee : ecart au bord gauche, ou au bord droit
/// selon l'accroche.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn pill_x(state: &State) -> f32 {
    let wc = state.config.collapsed_size.0 as f32;
    let sw = state.surface_w;
    let (_, right, _, left) = state.config.margin;
    if state.config.anchor.is_left() {
        left as f32
    } else if sw > 0.0 {
        sw - right as f32 - wc
    } else {
        0.0
    }
}

/// Position verticale (haut, hauteur) du panneau dans la surface (Linux).
/// `margin.0` est le haut de la pastille ; deplie vers le haut, le bas du
/// panneau s'aligne sur le bas de la pastille. Toujours borne a l'ecran.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn panel_rect(state: &State) -> (f32, f32) {
    let top = state.config.margin.0.max(0) as f32;
    let hc = state.config.collapsed_size.1 as f32;
    let (h, top) = if state.collapsed {
        (hc, top)
    } else {
        let he = state.config.expanded_size.1 as f32;
        let t = if state.expand_up { top + hc - he } else { top };
        (he, t)
    };
    let h_screen = state.surface_h;
    if h_screen <= 0.0 {
        return (top.max(0.0), h);
    }
    let h = h.min(h_screen);
    (top.clamp(0.0, (h_screen - h).max(0.0)), h)
}

/// Seuil (px) au-dela duquel un appui devient un deplacement et non un clic.
const DRAG_THRESHOLD: f32 = 4.0;

#[derive(Clone, Copy)]
struct Drag {
    /// Point de saisie, local a la surface.
    grab: (f32, f32),
    /// Le seuil a ete franchi : c'est un deplacement, pas un clic.
    moved: bool,
    /// Saisie sur la pastille repliee (un simple clic la deplie).
    from_pill: bool,
    /// Marge au moment de la saisie (Linux) : base du calcul au depot.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    origin_margin: (i32, i32, i32, i32),
}

/// Evenements pointeur utiles au glisser-deposer (et position de fenetre).
fn pointer_events(
    event: iced::Event,
    _status: iced::event::Status,
    _id: iced::window::Id,
) -> Option<Message> {
    use iced::mouse;
    match event {
        iced::Event::Mouse(mouse::Event::CursorMoved { position }) => {
            Some(Message::CursorMoved((position.x, position.y)))
        }
        iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
            Some(Message::DragRelease)
        }
        #[cfg(not(target_os = "linux"))]
        iced::Event::Window(iced::window::Event::Moved(p)) => {
            Some(Message::WindowMoved((p.x, p.y)))
        }
        #[cfg(target_os = "linux")]
        iced::Event::Window(iced::window::Event::Resized(size)) => {
            Some(Message::SurfaceResized((size.width, size.height)))
        }
        _ => None,
    }
}

/// Tampons d'edition de la page de reglages (chaines, validees a l'enregistrement).
#[derive(Default, Clone)]
struct SettingsDraft {
    url: String,
    token: String,
    refresh: String,
    groups: String,
    /// Une case par sévérité, indexée de 0 (Non classé) à 5 (Désastre).
    severities: [bool; 6],
    sound_enabled: bool,
    sound_file: String,
    theme: config::ThemeChoice,
}

fn draft_from(cfg: &Config) -> SettingsDraft {
    SettingsDraft {
        url: cfg.zabbix_url.clone(),
        token: cfg.zabbix_token.clone(),
        theme: cfg.theme,
        refresh: cfg.refresh_secs.to_string(),
        groups: cfg.groups.join(", "),
        severities: {
            let mut flags = [false; 6];
            for s in cfg.effective_severities() {
                flags[s as usize] = true;
            }
            flags
        },
        sound_enabled: cfg.sound_enabled,
        sound_file: cfg.sound_file.clone(),
    }
}

/// Valide le brouillon dans la config (ignore les champs invalides/vides).
fn apply_draft(cfg: &mut Config, d: &SettingsDraft) {
    cfg.zabbix_url = d.url.trim().to_string();
    cfg.zabbix_token = d.token.trim().to_string();
    if let Ok(r) = d.refresh.trim().parse::<u64>() {
        if r > 0 {
            cfg.refresh_secs = r;
        }
    }
    // Vide = tous les groupes (choix explicite, donc on l'accepte).
    cfg.groups = d
        .groups
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    // Aucune case cochee : on garde l'ancien choix plutot que de tout masquer.
    let chosen: Vec<u8> = (0u8..=5).filter(|s| d.severities[*s as usize]).collect();
    if !chosen.is_empty() {
        cfg.severities = chosen;
    }
    cfg.theme = d.theme;
    cfg.sound_enabled = d.sound_enabled;
    if !d.sound_file.trim().is_empty() {
        cfg.sound_file = d.sound_file.trim().to_string();
    }
}

#[derive(Debug, Clone)]
enum Message {
    Tick,
    Fetched(Result<Vec<Problem>, String>),
    ToggleCollapsed,
    OpenSettings,
    CloseSettings,
    SaveSettings,
    DraftUrl(String),
    DraftToken(String),
    DraftRefresh(String),
    DraftGroups(String),
    DraftSoundFile(String),
    DraftSeverity(u8, bool),
    DraftTheme(config::ThemeChoice),
    DraftSoundEnabled(bool),
    CopyProblem(String),
    /// Fenetre ouverte (backend non-Linux) : capture son identifiant.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    WindowOpened(iced::window::Id),
    /// Appui sur une zone de saisie (true = pastille repliee).
    DragPress(bool),
    CursorMoved((f32, f32)),
    DragRelease,
    /// Fenetre deplacee (backend non-Linux).
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    WindowMoved((f32, f32)),
    /// Region de clic (x, y, w, h) du panneau (consommee par le backend Linux).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    SetInputRegion((i32, i32, i32, i32)),
    /// Nouvelle taille de la surface plein ecran (Linux).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    SurfaceResized((f32, f32)),
    /// Taille de l'ecran de la fenetre (hors Linux).
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    MonitorSize(Option<iced::Size>),
    /// Bascule de phase du clignotement.
    Blink,
    /// Ferme l'application.
    Quit,
    /// Réduit dans la barre des tâches (hors Linux, qui n'en a pas ici).
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Minimize,
    /// Mode clair/sombre annonce par le systeme.
    SystemTheme(iced::theme::Mode),
}

/// Joue le son d'alerte en tache detachee (pw-play, PipeWire). Echec silencieux.
#[cfg(target_os = "linux")]
fn play_alert(sound_file: &str) {
    let _ = std::process::Command::new("pw-play")
        .arg(sound_file)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// Son sur les plateformes non-Linux : lecture du fichier via rodio, sur un
/// thread detache (le flux audio doit vivre jusqu'a la fin du son). Echec silencieux.
#[cfg(not(target_os = "linux"))]
fn play_alert(sound_file: &str) {
    let path = sound_file.to_string();
    std::thread::spawn(move || {
        let Ok((_stream, handle)) = rodio::OutputStream::try_default() else {
            return;
        };
        let Ok(file) = std::fs::File::open(&path) else {
            return;
        };
        let Ok(source) = rodio::Decoder::new(std::io::BufReader::new(file)) else {
            return;
        };
        let Ok(sink) = rodio::Sink::try_new(&handle) else {
            return;
        };
        sink.append(source);
        sink.sleep_until_end();
    });
}

fn update(state: &mut State, message: Message) -> Command<Message> {
    let cmd = handle(state, message);
    // Linux : la region de clic suit le panneau (position, taille, etat).
    #[cfg(target_os = "linux")]
    let cmd = Command::batch([cmd, sync_input_region(state)]);
    cmd
}

fn handle(state: &mut State, message: Message) -> Command<Message> {
    match message {
        Message::Tick => {
            // Le systeme n'annonce que les changements : on demande l'etat actuel.
            if !state.theme_asked {
                state.theme_asked = true;
                return iced::system::theme().map(Message::SystemTheme);
            }
            // Position de fenetre stabilisee depuis 1 s : on l'enregistre.
            if let Some(t) = state.position_dirty_at {
                if t.elapsed() >= Duration::from_secs(1) {
                    state.position_dirty_at = None;
                    if let Err(e) = state.config.save() {
                        state.error = Some(format!("sauvegarde config : {e}"));
                    }
                }
            }
            let due = state
                .last_fetch
                .map(|t| t.elapsed() >= Duration::from_secs(state.config.refresh_secs))
                .unwrap_or(true);
            if !state.fetching && due {
                state.fetching = true;
                let url = state.config.effective_url();
                let token = state.config.effective_token();
                let groups = state.config.groups.clone();
                let severities = state.config.effective_severities();
                let ignore = state.config.ignore_problems.clone();
                return Command::perform(
                    zabbix::fetch(url, token, groups, severities, ignore),
                    Message::Fetched,
                );
            }
            Command::none()
        }
        Message::Fetched(result) => {
            state.fetching = false;
            state.last_fetch = Some(Instant::now());
            match result {
                Ok(problems) => {
                    let current: HashSet<String> =
                        problems.iter().map(|p| p.eventid.clone()).collect();
                    if state.seeded {
                        let new: Vec<String> = current
                            .iter()
                            .filter(|id| !state.known.contains(*id))
                            .cloned()
                            .collect();
                        if !new.is_empty() && state.config.sound_enabled {
                            play_alert(&state.config.sound_file);
                        }
                        // Replie : a signaler jusqu'au prochain depli.
                        if state.collapsed {
                            state.unseen.extend(new);
                        }
                    }
                    // Un probleme resolu entre-temps ne fait plus clignoter.
                    state.unseen.retain(|id| current.contains(id));
                    if state.unseen.is_empty() {
                        state.blink_on = false;
                    }
                    state.known = current;
                    state.seeded = true;
                    state.problems = problems;
                    state.error = None;
                }
                Err(e) => state.error = Some(e),
            }
            Command::none()
        }
        Message::ToggleCollapsed => {
            state.collapsed = !state.collapsed;
            if state.collapsed {
                state.settings_open = false;
                let size = state.config.collapsed_size;
                collapse_cmd(state, size)
            } else {
                mark_seen(state);
                let size = state.config.expanded_size;
                expand_cmd(state, size)
            }
        }
        Message::OpenSettings => {
            state.draft = draft_from(&state.config);
            state.settings_open = true;
            let was_collapsed = std::mem::replace(&mut state.collapsed, false);
            mark_seen(state);
            if was_collapsed {
                let size = state.config.expanded_size;
                expand_cmd(state, size)
            } else {
                Command::none()
            }
        }
        Message::CloseSettings => {
            state.settings_open = false;
            apply_theme(state, state.config.theme);
            Command::none()
        }
        Message::SaveSettings => {
            apply_draft(&mut state.config, &state.draft);
            apply_theme(state, state.config.theme);
            if let Err(e) = state.config.save() {
                state.error = Some(format!("sauvegarde config : {e}"));
            }
            state.settings_open = false;
            state.last_fetch = None; // force un refresh immediat
            Command::none()
        }
        Message::DraftUrl(v) => {
            state.draft.url = v;
            Command::none()
        }
        Message::DraftToken(v) => {
            state.draft.token = v;
            Command::none()
        }
        Message::DraftRefresh(v) => {
            state.draft.refresh = v;
            Command::none()
        }
        Message::DraftGroups(v) => {
            state.draft.groups = v;
            Command::none()
        }
        Message::DraftSoundFile(v) => {
            state.draft.sound_file = v;
            Command::none()
        }
        Message::DraftTheme(choice) => {
            // Apercu immediat ; Annuler restaure le theme enregistre.
            state.draft.theme = choice;
            apply_theme(state, choice);
            Command::none()
        }
        Message::DraftSeverity(level, on) => {
            state.draft.severities[level as usize] = on;
            Command::none()
        }
        Message::DraftSoundEnabled(b) => {
            state.draft.sound_enabled = b;
            Command::none()
        }
        Message::CopyProblem(s) => {
            state.copied_at = Some(Instant::now());
            iced::clipboard::write(s)
        }
        Message::WindowOpened(id) => {
            state.window_id = Some(id);
            iced::window::monitor_size(id).map(Message::MonitorSize)
        }
        Message::MonitorSize(size) => {
            state.monitor = size.map(|s| (s.width, s.height));
            Command::none()
        }
        Message::SurfaceResized((w, h)) => {
            if (w, h) != (state.surface_w, state.surface_h) {
                eprintln!("surface : {w} x {h}");
            }
            state.surface_w = w;
            state.surface_h = h;
            Command::none()
        }
        Message::Quit => iced::exit(),
        #[cfg(not(target_os = "linux"))]
        Message::Minimize => minimize_cmd(state),
        #[cfg(target_os = "linux")]
        Message::Minimize => Command::none(),
        Message::SystemTheme(mode) => {
            eprintln!("theme systeme : {mode:?}");
            state.system_mode = mode;
            DARK.store(
                resolve_dark(state.config.theme, mode),
                std::sync::atomic::Ordering::Relaxed,
            );
            Command::none()
        }
        Message::Blink => {
            state.blink_on = !state.blink_on;
            Command::none()
        }
        Message::DragPress(from_pill) => {
            state.drag = Some(Drag {
                grab: state.cursor,
                moved: false,
                from_pill,
                origin_margin: state.config.margin,
            });
            Command::none()
        }
        Message::CursorMoved(pos) => {
            state.cursor = pos;
            let Some(drag) = state.drag.as_mut() else {
                return Command::none();
            };
            let dx = pos.0 - drag.grab.0;
            let dy = pos.1 - drag.grab.1;
            if drag.moved {
                #[cfg(target_os = "linux")]
                {
                    let d = *drag;
                    drag_live(state, d, dx, dy);
                }
                return Command::none();
            }
            if dx.abs().max(dy.abs()) < DRAG_THRESHOLD {
                return Command::none();
            }
            // Seuil franchi : c'est un deplacement (declenche une seule fois).
            drag.moved = true;
            drag_move(state)
        }
        Message::DragRelease => match state.drag.take() {
            // Simple clic sur la pastille : on deplie.
            Some(d) if !d.moved && d.from_pill => Command::done(Message::ToggleCollapsed),
            // Fin de deplacement : on depose.
            Some(d) if d.moved => drag_drop(state, d),
            _ => Command::none(),
        },
        Message::WindowMoved((x, y)) => {
            // Windows annonce (-32000, -32000) quand la fenetre est reduite : ce
            // n'est pas une position choisie, l'enregistrer la perdrait hors ecran.
            if x < -10_000.0 || y < -10_000.0 {
                return Command::none();
            }
            // La position retenue est celle de la pastille : deplie vers le
            // haut ou a gauche, la fenetre est decalee de `shift`.
            let (sx, sy) = if state.collapsed {
                (0.0, 0.0)
            } else {
                state.shift
            };
            let (x, y) = (x + sx, y + sy);
            state.config.window_position = Some((x.round() as i32, y.round() as i32));
            state.position_dirty_at = Some(Instant::now());
            Command::none()
        }
        // Consommes par le backend Linux ; inertes ailleurs.
        Message::SetInputRegion(_) => Command::none(),
    }
}

/// Fixe la palette selon un choix de theme et le dernier mode du systeme.
fn apply_theme(state: &State, choice: config::ThemeChoice) {
    DARK.store(
        resolve_dark(choice, state.system_mode),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// Le widget est deplie : les nouveaux problemes sont vus, fin du clignotement.
fn mark_seen(state: &mut State) {
    state.unseen.clear();
    state.blink_on = false;
}

fn view(state: &State) -> Element<'_, Message> {
    let content = if state.collapsed {
        collapsed_view(state)
    } else if state.settings_open {
        settings_view(state)
    } else {
        expanded_view(state)
    };
    #[cfg(target_os = "linux")]
    let content = place(state, content);
    content
}

/// Page de reglages : edite le brouillon, enregistre dans le TOML.
fn settings_view(state: &State) -> Element<'_, Message> {
    let d = &state.draft;
    let label_w = Length::Fixed(118.0);

    let title = text("Réglages").size(16).color(pal_text());

    let url = row![
        text("URL Zabbix").size(12).color(pal_text()).width(label_w),
        text_input("https://zabbix.exemple.com", &d.url)
            .on_input(Message::DraftUrl)
            .size(12),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);

    let token = row![
        text("Token API").size(12).color(pal_text()).width(label_w),
        text_input("token", &d.token)
            .on_input(Message::DraftToken)
            .secure(true)
            .size(12),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);

    // Signale quand l'environnement prend le pas sur les champs ci-dessus.
    let env_override = std::env::var("ZABBIX_URL").is_ok_and(|s| !s.is_empty())
        || std::env::var("ZABBIX_TOKEN").is_ok_and(|s| !s.is_empty());
    let env_hint = if env_override {
        text("ZABBIX_URL / ZABBIX_TOKEN définis dans l'environnement : prioritaires")
            .size(10)
            .color(pal_peach())
    } else {
        text("").size(10)
    };

    let refresh = row![
        text("Refresh (s)")
            .size(12)
            .color(pal_text())
            .width(label_w),
        text_input("30", &d.refresh)
            .on_input(Message::DraftRefresh)
            .size(12),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);

    let groups = row![
        text("Groupes").size(12).color(pal_text()).width(label_w),
        text_input(
            "noms (ou ids), virgules, * accepté (vide = tous)",
            &d.groups
        )
        .on_input(Message::DraftGroups)
        .size(12),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);

    let sev_box = |level: u8| {
        checkbox(d.severities[level as usize])
            .label(severity_name(level))
            .on_toggle(move |on| Message::DraftSeverity(level, on))
            .size(16)
            .text_size(12)
    };
    let severity = column![
        text("Sévérités affichées").size(12).color(pal_text()),
        row![sev_box(5), sev_box(4), sev_box(3)].spacing(14),
        row![sev_box(2), sev_box(1), sev_box(0)].spacing(14),
    ]
    .spacing(8);

    let theme_radio = |label: &'static str, value: config::ThemeChoice| {
        radio(label, value, Some(d.theme), Message::DraftTheme)
            .size(16)
            .text_size(12)
    };
    let theme = row![
        text("Thème").size(12).color(pal_text()).width(label_w),
        theme_radio("Auto", config::ThemeChoice::Auto),
        theme_radio("Clair", config::ThemeChoice::Light),
        theme_radio("Sombre", config::ThemeChoice::Dark),
    ]
    .spacing(12)
    .align_y(iced::Alignment::Center);

    let sound = checkbox(d.sound_enabled)
        .label("Son sur nouveau problème")
        .on_toggle(Message::DraftSoundEnabled)
        .size(16)
        .text_size(12);

    let sound_file = row![
        text("Son").size(12).color(pal_text()).width(label_w),
        text_input("chemin .oga/.wav", &d.sound_file)
            .on_input(Message::DraftSoundFile)
            .size(12),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center);

    let actions = row![
        button(text("Enregistrer").size(12)).on_press(Message::SaveSettings),
        button(text("Annuler").size(12)).on_press(Message::CloseSettings),
    ]
    .spacing(8);

    let hint = text(format!("Fichier : {}", Config::path().display()))
        .size(9)
        .color(color_muted());

    let col = column![
        title, url, token, env_hint, refresh, groups, severity, theme, sound, sound_file, actions,
        hint
    ]
    .spacing(12)
    .padding(14);

    panel(scrollable(col))
}

/// Pastille repliee : compteur colore par la pire severite, clic pour deplier.
fn collapsed_view(state: &State) -> Element<'_, Message> {
    let count = state.problems.len();
    // Clignotement : fond a la couleur de la pire nouvelle alerte, texte sombre.
    let (bg, dot_color) = if state.blink_on && !state.unseen.is_empty() {
        (worst_unseen_color(state), pal_base())
    } else {
        (pal_base(), worst_color(state))
    };
    let muted = if bg == pal_base() {
        color_muted()
    } else {
        pal_base()
    };
    let content: Element<'_, Message> = if state.config.vertical {
        // Pastille etroite pour un bord d'ecran : point, compteur, legende.
        let (mark, value) = if dragging(state) {
            ("⤧", String::new())
        } else if state.error.is_some() {
            ("●", "!".to_string())
        } else {
            ("●", count.to_string())
        };
        container(
            column![
                text(mark).size(14).color(dot_color),
                text(value).size(18).color(dot_color),
                text("zbx").size(9).color(muted),
            ]
            .spacing(2)
            .align_x(iced::Alignment::Center),
        )
        .center(Length::Fill)
        .into()
    } else {
        let label = if dragging(state) {
            "⤧ relâcher pour déposer".to_string()
        } else if state.error.is_some() {
            "Zabbix · erreur".to_string()
        } else {
            format!("● Zabbix · {count}")
        };
        container(text(label).size(14).color(dot_color))
            .center_y(Length::Fill)
            .padding([0, 14])
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    };

    // Clic court = deplier (au relachement), appui + glisser = deplacer.
    mouse_area(panel_bg(content, bg))
        .on_press(Message::DragPress(true))
        .interaction(iced::mouse::Interaction::Grab)
        .into()
}

/// Vue depliee : liste complete + boutons.
fn expanded_view(state: &State) -> Element<'_, Message> {
    let count = state.problems.len();
    let title_text = if dragging(state) {
        "⤧ relâcher pour déposer".to_string()
    } else {
        format!("Zabbix · {count} problème(s)")
    };
    let title = text(title_text).size(16).color(pal_text());

    let copied = copied_recently(state);
    let copied_tag = if copied {
        text("✓ copié").size(11).color(pal_green())
    } else {
        text("").size(11)
    };

    let settings_btn =
        mouse_area(text("⚙").size(14).color(color_muted())).on_press(Message::OpenSettings);
    let collapse_btn = mouse_area(text("▴ replier").size(12).color(color_muted()))
        .on_press(Message::ToggleCollapsed);
    let quit_btn = mouse_area(text("✕").size(14).color(color_disaster()))
        .on_press(Message::Quit)
        .interaction(iced::mouse::Interaction::Pointer);

    // Zone de saisie pour deplacer le widget : poignee + titre + espace libre.
    let grip = text("⠿").size(14).color(color_muted());
    let drag_zone = mouse_area(
        row![grip, title, Space::new().width(Length::Fill)]
            .spacing(8)
            .align_y(iced::Alignment::Center),
    )
    .on_press(Message::DragPress(false))
    .interaction(iced::mouse::Interaction::Grab);

    #[cfg_attr(target_os = "linux", allow(unused_mut))]
    let mut header = row![drag_zone, copied_tag, settings_btn, collapse_btn];
    // Pas de barre des taches sous le layer-shell Linux : bouton inutile.
    #[cfg(not(target_os = "linux"))]
    {
        header = header.push(
            mouse_area(text("–").size(16).color(color_muted()))
                .on_press(Message::Minimize)
                .interaction(iced::mouse::Interaction::Pointer),
        );
    }
    let header = header.push(quit_btn)
        .spacing(10)
        .align_y(iced::Alignment::Center);

    let mut col = Column::new().spacing(8).padding(14).push(header);

    if let Some(err) = &state.error {
        col = col.push(text(format!("⚠ {err}")).size(12).color(color_disaster()));
    } else if count == 0 {
        col = col.push(text("Aucun problème actif").size(13).color(color_muted()));
    }

    for p in &state.problems {
        col = col.push(problem_row(p));
    }

    panel(scrollable(col))
}

/// Nouvelle marge laterale apres un deplacement horizontal `dx` : vers la
/// droite, la marge gauche augmente (bord gauche) ou la droite diminue.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn dropped_margin(
    origin: (i32, i32, i32, i32),
    corner: config::Corner,
    dx: f32,
) -> (i32, i32, i32, i32) {
    let (top, mut right, bottom, mut left) = origin;
    let dx = dx.round() as i32;
    if corner.is_left() {
        left = (left + dx).max(0);
    } else {
        right = (right - dx).max(0);
    }
    (top, right, bottom, left)
}

/// Un deplacement est-il en cours (seuil franchi, bouton encore enfonce) ?
fn dragging(state: &State) -> bool {
    state.drag.is_some_and(|d| d.moved)
}

/// Une copie a-t-elle eu lieu dans les 2 dernieres secondes ?
fn copied_recently(state: &State) -> bool {
    state
        .copied_at
        .map(|t| t.elapsed() < Duration::from_secs(2))
        .unwrap_or(false)
}

/// Couleur de la pire severite presente (ou vert si aucune).
fn worst_color(state: &State) -> Color {
    if state.error.is_some() {
        return color_disaster();
    }
    match state.problems.iter().map(|p| p.severity).max() {
        Some(sev) => severity_color(sev),
        None => pal_green(),
    }
}

/// Couleur de la pire severite parmi les nouveaux problemes non vus.
fn worst_unseen_color(state: &State) -> Color {
    state
        .problems
        .iter()
        .filter(|p| state.unseen.contains(&p.eventid))
        .map(|p| p.severity)
        .max()
        .map(severity_color)
        .unwrap_or_else(pal_peach)
}

/// Ligne cliquable : un clic copie "hôte · intitulé" dans le presse-papier.
fn problem_row(p: &Problem) -> Element<'_, Message> {
    let sev_color = severity_color(p.severity);
    let head = text(format!("{} · {}", severity_label(p.severity), p.host))
        .size(13)
        .color(sev_color);
    let name = text(p.name.clone()).size(12).color(pal_text());
    let age = text(format!("depuis {}", human_age(p.clock)))
        .size(10)
        .color(color_muted());

    let inner = container(column![head, name, age].spacing(2))
        .padding(8)
        .width(Length::Fill);

    mouse_area(inner)
        .on_press(Message::CopyProblem(format!("{} · {}", p.host, p.name)))
        .into()
}

fn severity_label(sev: u8) -> &'static str {
    match sev {
        5 => "DÉSASTRE",
        4 => "HAUTE",
        3 => "MOYENNE",
        2 => "AVERT.",
        1 => "INFO",
        _ => "NON CLASSÉ",
    }
}

/// Nom complet d'une sévérité (cases des réglages).
fn severity_name(sev: u8) -> &'static str {
    match sev {
        5 => "Désastre",
        4 => "Haute",
        3 => "Moyenne",
        2 => "Avertissement",
        1 => "Information",
        _ => "Non classé",
    }
}

fn severity_color(sev: u8) -> Color {
    match sev {
        5 => color_disaster(),
        4 => pal_peach(),
        3 => pal_yellow(),
        2 => pal_teal(),
        1 => pal_blue(),
        _ => color_muted(),
    }
}

// ---- Palettes Catppuccin : Mocha (sombre) et Latte (clair) ----

/// Palette active, lue a chaque dessin. Un booleen global suffit : il n'y a
/// qu'une fenetre et le changement de theme declenche toujours un redessin.
static DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn is_dark() -> bool {
    DARK.load(std::sync::atomic::Ordering::Relaxed)
}

/// Choisit une couleur selon la palette active : (sombre, clair).
fn pick(dark: (u8, u8, u8), light: (u8, u8, u8)) -> Color {
    let (r, g, b) = if is_dark() { dark } else { light };
    Color::from_rgb8(r, g, b)
}

/// Le theme est-il sombre, selon le choix de la config et le mode du systeme ?
/// Sans preference systeme (`Mode::None`), on garde le sombre d'origine.
fn resolve_dark(choice: config::ThemeChoice, system: iced::theme::Mode) -> bool {
    match choice {
        config::ThemeChoice::Dark => true,
        config::ThemeChoice::Light => false,
        config::ThemeChoice::Auto => system != iced::theme::Mode::Light,
    }
}

fn pal_base() -> Color {
    pick((0x1e, 0x1e, 0x2e), (0xef, 0xf1, 0xf5))
}
fn pal_text() -> Color {
    pick((0xcd, 0xd6, 0xf4), (0x4c, 0x4f, 0x69))
}
fn pal_peach() -> Color {
    pick((0xfa, 0xb3, 0x87), (0xfe, 0x64, 0x0b))
}
fn pal_yellow() -> Color {
    pick((0xf9, 0xe2, 0xaf), (0xdf, 0x8e, 0x1d))
}
fn pal_green() -> Color {
    pick((0xa6, 0xe3, 0xa1), (0x40, 0xa0, 0x2b))
}
fn pal_teal() -> Color {
    pick((0x94, 0xe2, 0xd5), (0x17, 0x92, 0x99))
}
fn pal_blue() -> Color {
    pick((0x89, 0xb4, 0xfa), (0x1e, 0x66, 0xf5))
}
fn color_disaster() -> Color {
    pick((0xf3, 0x8b, 0xa8), (0xd2, 0x0f, 0x39))
}
fn color_muted() -> Color {
    pick((0xa6, 0xad, 0xc8), (0x6c, 0x6f, 0x85))
}

/// Rendu lisible d'une anciennete a partir d'un timestamp Unix (secondes).
fn human_age(clock: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(clock);
    let mut secs = (now - clock).max(0);
    let days = secs / 86_400;
    secs %= 86_400;
    let hours = secs / 3_600;
    secs %= 3_600;
    let mins = secs / 60;

    if days > 0 {
        format!("{days}j {hours}h")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

/// Surface transparente : les coins arrondis du panneau laissent voir derriere.
fn style(_state: &State, _theme: &Theme) -> iced::theme::Style {
    iced::theme::Style {
        background_color: Color::TRANSPARENT,
        text_color: pal_text(),
    }
}

/// Enveloppe le contenu dans un panneau Mocha a coins arrondis.
fn panel<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    panel_bg(content, pal_base())
}

/// Panneau arrondi avec un fond donne (clignotement de la pastille).
fn panel_bg<'a>(content: impl Into<Element<'a, Message>>, bg: Color) -> Element<'a, Message> {
    container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_theme| container::Style {
            background: Some(bg.into()),
            border: iced::Border {
                radius: 14.0.into(),
                ..Default::default()
            },
            text_color: Some(pal_text()),
            ..Default::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use config::Corner;

    #[test]
    fn theme_follows_system_unless_forced() {
        use config::ThemeChoice::*;
        use iced::theme::Mode;
        assert!(!resolve_dark(Auto, Mode::Light));
        assert!(resolve_dark(Auto, Mode::Dark));
        // Sans preference systeme : sombre, comme avant.
        assert!(resolve_dark(Auto, Mode::None));
        assert!(resolve_dark(Dark, Mode::Light));
        assert!(!resolve_dark(Light, Mode::Dark));
    }

    #[test]
    fn drop_follows_anchor_side() {
        let m = (40, 10, 20, 30);
        assert_eq!(dropped_margin(m, Corner::TopRight, 50.0), (40, 0, 20, 30));
        assert_eq!(dropped_margin(m, Corner::TopLeft, 50.0), (40, 10, 20, 80));
        assert_eq!(
            dropped_margin(m, Corner::BottomRight, -5.0),
            (40, 15, 20, 30)
        );
    }

    fn state_with(h: f32, top: i32, collapsed: bool, up: bool) -> State {
        let mut s = State::default();
        s.config.collapsed_size = (44, 96);
        s.config.expanded_size = (380, 560);
        s.config.margin = (top, 0, 0, 0);
        s.surface_h = h;
        s.collapsed = collapsed;
        s.expand_up = up;
        s
    }

    #[test]
    fn panel_x_follows_side_and_clamps() {
        let mut s = state_with(1152.0, 0, true, false);
        s.surface_w = 2752.0;
        s.config.anchor = Corner::TopLeft;
        s.config.margin = (0, 0, 0, 6);
        assert_eq!(panel_x(&s), 6.0);
        s.config.anchor = Corner::TopRight;
        s.config.margin = (0, 10, 0, 0);
        assert_eq!(panel_x(&s), 2752.0 - 10.0 - 44.0);
        // Deplie vers la gauche : bord droit aligne sur celui de la pastille.
        s.collapsed = false;
        s.expand_left = true;
        assert_eq!(panel_x(&s), 2752.0 - 10.0 - 380.0);
        // Vers la droite mais trop pres du bord : borne a l'ecran.
        s.expand_left = false;
        assert_eq!(panel_x(&s), 2752.0 - 380.0);
        // Marge aberrante : borne a l'ecran.
        s.config.margin = (0, 5000, 0, 0);
        assert_eq!(panel_x(&s), 0.0);
    }

    #[test]
    fn panel_rect_expands_up_and_clamps() {
        // Replie : la pastille a sa place.
        assert_eq!(
            panel_rect(&state_with(1152.0, 900, true, false)),
            (900.0, 96.0)
        );
        // Deplie vers le haut : bas du panneau = bas de la pastille.
        assert_eq!(
            panel_rect(&state_with(1152.0, 900, false, true)),
            (436.0, 560.0)
        );
        // Vers le bas mais trop pres du bord : borne a l'ecran.
        assert_eq!(
            panel_rect(&state_with(1152.0, 800, false, false)),
            (592.0, 560.0)
        );
        // Vers le haut depuis le haut : borne a 0.
        assert_eq!(
            panel_rect(&state_with(1152.0, 100, false, true)),
            (0.0, 560.0)
        );
        // Hauteur inconnue : pas de bornage haut.
        assert_eq!(
            panel_rect(&state_with(0.0, 900, false, false)),
            (900.0, 560.0)
        );
    }
}
