# zabbix-widget

Widget « toujours visible » listant les problèmes Zabbix actifs, écrit en Rust
avec [iced](https://iced.rs).

- **Linux** : overlay [wlr-layer-shell](https://wayland.app/protocols/wlr-layer-shell-unstable-v1),
  visible sur tous les espaces de travail, au-dessus des fenêtres, sans réserver
  d'espace écran. Nécessite un compositeur compatible (COSMIC, Sway, Hyprland,
  river, niri...). **Ne fonctionne pas sous GNOME** (Mutter n'implémente pas
  layer-shell).
- **Windows** : fenêtre sans bordure toujours au premier plan. Pas d'affichage
  sur tous les bureaux virtuels.

## Fonctionnalités

- Pastille repliée (`● Zabbix · N`, colorée selon la pire sévérité), clic pour
  déplier la liste complète.
- Filtrage des problèmes « fantômes » que l'interface Zabbix masque mais que
  l'API renvoie : trigger désactivé, hôte désactivé, item désactivé, dépendance
  en problème. Problèmes acquittés et supprimés (maintenance) exclus.
- Motifs d'intitulés à ignorer (`ignore_problems`).
- Son à l'apparition d'un **nouveau** problème (pas au démarrage).
- La pastille repliée **clignote** (fond à la couleur de la pire nouvelle
  alerte) tant que le widget n'a pas été déplié depuis l'apparition d'un
  nouveau problème. Un problème résolu entre-temps cesse de compter.
- Le widget se déplie **vers le centre de l'écran** (en bas vers le haut, à droite
  vers la gauche) et reste toujours entièrement dans l'écran.
- Glisser-déposer pour le déplacer (le clic simple déplie).
- Clic sur un problème : copie `hôte · intitulé` dans le presse-papier.
- Page de réglages intégrée (⚙), persistée dans un fichier TOML.
- Thème Catppuccin Mocha (sombre) ou Latte (clair), qui suit la préférence du
  système et change en direct ; coins arrondis.

Compatible Zabbix ≥ 6.0 (authentification par token API, en-tête `Bearer`).

## Installation

Les paquets sont publiés dans les [Releases](../../releases).

### Fedora

```bash
sudo dnf install ./zabbix-widget-*.x86_64.rpm
```

### Debian / Ubuntu

```bash
sudo apt install ./zabbix-widget_*_amd64.deb
```

### Windows

Décompresser `zabbix-widget-windows-x86_64.zip` et lancer `zabbix-widget.exe`.
L'exécutable embarque son icône (explorateur, barre des tâches). Le bouton **–**
de l'en-tête réduit le widget dans la barre des tâches (un clic sur son icône le
rouvre) et **✕** ferme l'application.
Le binaire n'est pas signé : SmartScreen affichera un avertissement au premier
lancement. Démarrage automatique : placer un raccourci dans `shell:startup`
(Win+R, `shell:startup`).

## Configuration

Au premier lancement, un fichier de configuration est créé :

| Plateforme | Emplacement |
|---|---|
| Linux | `$XDG_CONFIG_HOME/zabbix-widget/config.toml` (par défaut `~/.config/...`) |
| Windows | `%APPDATA%\zabbix-widget\config.toml` |

La plupart des réglages sont modifiables depuis la page ⚙ du widget.

| Clé | Rôle | Défaut |
|---|---|---|
| `zabbix_url` | URL de base Zabbix ou endpoint `api_jsonrpc.php` | vide |
| `zabbix_token` | token API Zabbix | vide |
| `theme` | `auto` (suit le système), `light` ou `dark` ; réglable dans la page ⚙ avec aperçu immédiat | `auto` |
| `refresh_secs` | intervalle de rafraîchissement (s) | `30` |
| `severities` | sévérités affichées : `0` Non classé, `1` Information, `2` Avertissement, `3` Moyenne, `4` Haute, `5` Désastre | `[4, 5]` |
| `groups` | groupes d'hôtes **par nom** (joker `*` accepté, ex. `"ENV_*"`) ou par identifiant ; vide = tous | `[]` |
| `ignore_problems` | intitulés à ignorer, joker `*` | `[]` |
| `sound_enabled` | son sur nouveau problème | `true` |
| `sound_file` | fichier son | son système |
| `collapsed_size` / `expanded_size` | tailles replié / déplié | `[168, 38]` / `[380, 560]` |
| `margin` | haut, droite, bas, gauche (Linux) : haut = position verticale de la pastille, gauche ou droite (selon `anchor`) = écart au bord, bas inutilisé | `[12, 12, 0, 0]` |
| `anchor` | bord d'accroche (Linux) : `*-left` ou `*-right` ; `top-`/`bottom-` sont équivalents | `top-right` |
| `ignore_exclusive_zones` | ignorer les zones réservées des panneaux/docks (Linux) : la position verticale part alors du haut réel de l'écran | `false` |
| `vertical` | pastille repliée verticale, pour un bord d'écran | `false` |

### Groupes et sévérités

```toml
groups = ["ENV_PROD", "ENV_PMP"]   # noms exacts ; "ENV_*" pour un motif
severities = [3, 4, 5]             # Moyenne, Haute et Désastre
```

Un nom ou un motif qui ne correspond à aucun groupe affiche une erreur dans le
widget au lieu de l'ignorer (sinon les problèmes de tous les groupes
apparaîtraient). Les anciennes clés `group_ids` et `severity_min` sont encore
lues puis converties ; la page ⚙ propose une case par sévérité.

### Exemple : au-dessus d'un dock vertical à gauche

Un dock réserve toute la bande de son bord : sans `ignore_exclusive_zones`, le
widget serait repoussé à côté du dock. Avec, les marges partent du bord réel de
l'écran, la marge haute doit donc dégager le panneau supérieur.

```toml
anchor = "top-left"
ignore_exclusive_zones = true
vertical = true
collapsed_size = [44, 96]
margin = [44, 0, 0, 6]   # haut, droite, bas, gauche
```

Le glisser-déposer ajuste ensuite la position finement.

Sous Linux, la surface layer-shell couvre tout l'écran et reste transparente ;
seule la zone du panneau capte les clics (région d'entrée), ailleurs les clics
passent au dock et aux fenêtres. La surface ne bouge jamais : pendant un
glisser-déposer, le panneau est redessiné sous le curseur, et la taille de
l'écran connue détermine le sens du dépli.

Sous Unix, le fichier est écrit en mode `0600` puisqu'il peut contenir le token.

### Variables d'environnement

`ZABBIX_URL` et `ZABBIX_TOKEN`, si définies, **priment** sur le fichier. Pratique
pour garder le token hors du fichier de configuration.

### Motifs `ignore_problems`

Le joker `*` remplace toute suite de caractères. **Sans joker, la
correspondance est exacte**, ce qui permet de cibler un intitulé précis sans
masquer ses variantes plus longues.

```toml
ignore_problems = [
    "Datastore *: espace libre < *",
    "La machine doit être redémarrée (mise à jour de sécurité)",
]
```

## Lancement (Linux)

Les paquets installent une entrée de menu « Zabbix Widget » et une entrée
d'autostart XDG (`/etc/xdg/autostart`) : le widget démarre avec la session
(COSMIC, KDE, Sway avec `dex`...) et se lance aussi à la demande depuis le menu.
Une seule instance tourne à la fois ; relancer l'appli pendant qu'elle tourne
ne fait rien.

Le bouton **✕** de l'en-tête (widget déplié) ferme l'application. Pour qu'elle
ne démarre plus avec la session, supprimer l'entrée d'autostart de son
utilisateur :

```bash
mkdir -p ~/.config/autostart
printf '[Desktop Entry]\nType=Application\nName=Zabbix Widget\nHidden=true\n' \
  > ~/.config/autostart/zabbix-widget.desktop
```

Les identifiants se règlent dans la page ⚙ ou le fichier de configuration.
`ZABBIX_URL` et `ZABBIX_TOKEN` restent prioritaires s'ils sont présents dans
l'environnement de la session.

Le son utilise `pw-play` (paquet `pipewire-utils` sous Fedora, `pipewire-bin`
sous Debian/Ubuntu).

## Compilation depuis les sources

```bash
cargo build --release
cargo test --release
```

Compilation croisée Windows depuis Linux (MinGW requis) :

```bash
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

Paquets :

```bash
cargo install cargo-deb cargo-generate-rpm
cargo deb            # target/debian/*.deb
cargo generate-rpm   # target/generate-rpm/*.rpm
```

Note de portabilité : un binaire Linux exige la version de glibc du système où
il a été compilé. La CI compile sur Ubuntu 22.04 (glibc 2.35) pour que les
paquets fonctionnent sur Debian 12+, Ubuntu 22.04+ et les Fedora récentes.

## Publier une version

1. Mettre à jour `version` dans `Cargo.toml`.
2. `git tag v<version> && git push --tags`
3. La CI construit le `.deb`, le `.rpm`, l'archive Linux et le `.zip` Windows,
   puis les attache à une Release GitHub.

## Note technique : patch de `winit-core`

`iced_layershell` 0.19 contient un `match` non exhaustif sur l'enum
`NativeKeyCode` de `winit-core` 0.31 (bêta), qui est devenu `non_exhaustive` et
a gagné une variante `Ohos` (OpenHarmony). En l'état, `iced_layershell` ne
compile contre aucune version publiée de `winit-core`.

Contournement : `vendor/winit-core/` est une copie de `winit-core`
0.31.0-beta.4 dont la variante `Ohos` a été retirée de `NativeKeyCode`,
injectée via `[patch.crates-io]` dans `Cargo.toml`. Sans effet hors Linux. À
supprimer dès que `iced_layershell` gère cette variante.

## Licence

MIT
