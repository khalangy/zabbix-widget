//! Configuration persistée du widget.
//!
//! Emplacement :
//! - Windows : `%APPDATA%\zabbix-widget\config.toml`
//! - Autres : `$XDG_CONFIG_HOME/zabbix-widget/config.toml`, sinon
//!   `~/.config/zabbix-widget/config.toml`
//!
//! Source de vérité sur disque, lue au démarrage et réécrite par la page de
//! réglages. En cas de fichier absent ou illisible, on repart des défauts.
//!
//! Identifiants Zabbix : les variables d'environnement `ZABBIX_URL` /
//! `ZABBIX_TOKEN` sont prioritaires ; à défaut, on prend `zabbix_url` /
//! `zabbix_token` de ce fichier.

use serde::{Deserialize, Serialize};

/// Son par défaut selon la plateforme.
#[cfg(target_os = "linux")]
const DEFAULT_SOUND: &str = "/usr/share/sounds/freedesktop/stereo/dialog-warning.oga";
#[cfg(target_os = "windows")]
const DEFAULT_SOUND: &str = r"C:\Windows\Media\Windows Notify System Generic.wav";
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
const DEFAULT_SOUND: &str = "/System/Library/Sounds/Glass.aiff";

/// Bord d'accroche de la surface (Linux). Seul le côté gauche/droite compte :
/// la position verticale est la marge haute (`margin[0]`), quel que soit le
/// coin. Les variantes `bottom-*` restent acceptées pour compatibilité.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Corner {
    #[default]
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
}

impl Corner {
    pub fn is_left(self) -> bool {
        matches!(self, Corner::TopLeft | Corner::BottomLeft)
    }
}

/// Thème visuel : suit le système par défaut, ou imposé.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeChoice {
    #[default]
    Auto,
    Light,
    Dark,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// URL Zabbix (base ou endpoint api_jsonrpc.php). Écrasée par ZABBIX_URL.
    pub zabbix_url: String,
    /// Token API Zabbix. Écrasé par ZABBIX_TOKEN.
    pub zabbix_token: String,
    /// Thème : `auto` (suit le système), `light` ou `dark`.
    pub theme: ThemeChoice,
    /// Intervalle de rafraîchissement effectif (secondes).
    pub refresh_secs: u64,
    /// Sévérités affichées : 0 = Non classé, 1 = Information, 2 = Avertissement,
    /// 3 = Moyenne, 4 = Haute, 5 = Désastre.
    pub severities: Vec<u8>,
    /// Ancien réglage (plancher de sévérité) : converti en `severities` au
    /// chargement puis supprimé du fichier.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity_min: Option<u8>,
    /// Groupes d'hôtes interrogés, par nom (joker `*` accepté) ou par
    /// identifiant numérique. Vide = tous ceux visibles par le token.
    /// L'ancien nom de clé `group_ids` reste accepté.
    #[serde(alias = "group_ids")]
    pub groups: Vec<String>,
    /// Intitulés de problèmes à ignorer. Joker `*` ; sans joker, égalité stricte.
    pub ignore_problems: Vec<String>,
    /// Jouer un son à l'apparition d'un nouveau problème.
    pub sound_enabled: bool,
    /// Fichier son.
    pub sound_file: String,
    /// Taille de la surface repliée (largeur, hauteur).
    pub collapsed_size: (u32, u32),
    /// Taille de la surface dépliée (largeur, hauteur).
    pub expanded_size: (u32, u32),
    /// Marge (haut, droite, bas, gauche) de la surface (Linux uniquement).
    /// Mise à jour par glisser-déposer. Seules les marges des bords du coin
    /// d'accroche comptent.
    pub margin: (i32, i32, i32, i32),
    /// Coin d'accroche (Linux) : top-right, top-left, bottom-right, bottom-left.
    pub anchor: Corner,
    /// Ignorer les zones réservées par les panneaux et docks (Linux). Les
    /// marges partent alors du bord réel de l'écran : nécessaire pour se
    /// placer dans une bande occupée par un dock (ex. au-dessus d'un dock
    /// vertical), la marge doit alors dégager le panneau.
    pub ignore_exclusive_zones: bool,
    /// Pastille repliée verticale (point + compteur empilés), pour un bord
    /// d'écran. Adapter `collapsed_size` (ex. [44, 96]).
    pub vertical: bool,
    /// Position de la fenêtre (hors Linux), mise à jour par glisser-déposer.
    pub window_position: Option<(i32, i32)>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            zabbix_url: String::new(),
            zabbix_token: String::new(),
            theme: ThemeChoice::Auto,
            refresh_secs: 30,
            severities: vec![4, 5],
            severity_min: None,
            groups: Vec::new(),
            ignore_problems: Vec::new(),
            sound_enabled: true,
            sound_file: DEFAULT_SOUND.to_string(),
            collapsed_size: (168, 38),
            expanded_size: (380, 560),
            margin: (12, 12, 0, 0),
            anchor: Corner::TopRight,
            ignore_exclusive_zones: false,
            vertical: false,
            window_position: None,
        }
    }
}

/// Marge maximale plausible (8K logique). Au-delà, le widget serait hors écran.
const MAX_MARGIN: i32 = 7680;

/// Ramène une marge aberrante (hors écran) à la valeur par défaut, et les
/// valeurs négatives à 0. Évite qu'un widget perdu hors écran le reste.
pub fn sane_margin(m: (i32, i32, i32, i32)) -> (i32, i32, i32, i32) {
    let (t, r, b, l) = m;
    if [t, r, b, l].iter().any(|v| *v > MAX_MARGIN) {
        return Config::default().margin;
    }
    (t.max(0), r.max(0), b.max(0), l.max(0))
}

impl Config {
    /// Dossier de config selon la plateforme.
    fn dir() -> std::path::PathBuf {
        #[cfg(target_os = "windows")]
        {
            let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
            std::path::PathBuf::from(base).join("zabbix-widget")
        }
        #[cfg(not(target_os = "windows"))]
        {
            let base = std::env::var("XDG_CONFIG_HOME")
                .ok()
                .filter(|s| !s.is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| {
                    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
                    std::path::PathBuf::from(home).join(".config")
                });
            base.join("zabbix-widget")
        }
    }

    /// Chemin du fichier de config.
    pub fn path() -> std::path::PathBuf {
        Self::dir().join("config.toml")
    }

    /// Charge la config ; si le fichier manque, en écrit un avec les défauts.
    pub fn load_or_create() -> Config {
        let path = Self::path();
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let mut cfg: Config = toml::from_str(&text).unwrap_or_else(|e| {
                    eprintln!("config illisible ({e}), défauts utilisés");
                    Config::default()
                });
                cfg.margin = sane_margin(cfg.margin);
                cfg.migrate_legacy();
                // Position corrompue (fenetre reduite sous Windows) : on l'oublie.
                if cfg.window_position.is_some_and(|(x, y)| x < -10_000 || y < -10_000) {
                    cfg.window_position = None;
                }
                cfg
            }
            Err(_) => {
                let cfg = Config::default();
                let _ = cfg.save();
                cfg
            }
        }
    }

    /// Écrit la config sur disque (crée le dossier au besoin). Sous Unix, le
    /// fichier est restreint à l'utilisateur (0600) car il peut contenir le token.
    pub fn save(&self) -> Result<(), String> {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, text).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    /// Convertit les anciens réglages (`severity_min`) vers les actuels.
    fn migrate_legacy(&mut self) {
        if let Some(min) = self.severity_min.take() {
            self.severities = (min.min(5)..=5).collect();
        }
    }

    /// Sévérités à demander à l'API : valides (0 à 5), triées, sans doublon.
    /// Une liste vide retombe sur Haute + Désastre plutôt que de tout masquer.
    pub fn effective_severities(&self) -> Vec<u8> {
        let mut v: Vec<u8> = self
            .severities
            .iter()
            .copied()
            .filter(|s| *s <= 5)
            .collect();
        v.sort_unstable();
        v.dedup();
        if v.is_empty() {
            vec![4, 5]
        } else {
            v
        }
    }

    /// URL effective : ZABBIX_URL si définie, sinon le fichier.
    pub fn effective_url(&self) -> String {
        std::env::var("ZABBIX_URL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.zabbix_url.clone())
    }

    /// Token effectif : ZABBIX_TOKEN si défini, sinon le fichier.
    pub fn effective_token(&self) -> String {
        std::env::var("ZABBIX_TOKEN")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.zabbix_token.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sane_margin_resets_offscreen() {
        // Cas réel : marge haute partie à 37489 après un glisser divergent.
        assert_eq!(sane_margin((37489, 0, 0, 0)), Config::default().margin);
    }

    #[test]
    fn sane_margin_keeps_plausible_and_clamps_negative() {
        assert_eq!(sane_margin((300, 900, 0, 0)), (300, 900, 0, 0));
        assert_eq!(sane_margin((-5, 40, 0, -1)), (0, 40, 0, 0));
    }

    #[test]
    fn legacy_keys_are_migrated() {
        let mut cfg: Config =
            toml::from_str("severity_min = 3\ngroup_ids = [\"541\", \"981\"]").unwrap();
        cfg.migrate_legacy();
        assert_eq!(cfg.severities, vec![3, 4, 5]);
        assert_eq!(cfg.groups, vec!["541", "981"]);
        // Le plancher disparait du fichier reecrit.
        assert!(!toml::to_string(&cfg).unwrap().contains("severity_min"));
    }

    #[test]
    fn severities_are_sanitized() {
        let mut cfg = Config::default();
        cfg.severities = vec![5, 2, 2, 9];
        assert_eq!(cfg.effective_severities(), vec![2, 5]);
        cfg.severities.clear();
        assert_eq!(cfg.effective_severities(), vec![4, 5]);
    }
}
