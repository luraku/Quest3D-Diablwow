//! Arbre de widgets FrameXML : types de cadres officiels Blizzard et hiérarchie
//! stockée sous forme d'arène (index stable, résolution des ancres par nom).

use std::collections::HashMap;

/// Sous-ensemble complet des types de cadres FrameXML requis par TSK-440 et DEC-028.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetKind {
    Frame,
    Button,
    CheckButton,
    StatusBar,
    Texture,
    FontString,
    EditBox,
    ScrollFrame,
    Slider,
    Model,
    PlayerModel,
    DressUpModel,
    /// TSK-541 : image composee par l'hote (tuiles de minicarte), comme un
    /// modele : `GuiModelTargets` sous le nom du widget.
    Minimap,
    Cooldown,
    GameTooltip,
    SimpleHTML,
    MessageFrame,
    ScrollingMessageFrame,
}

impl WidgetKind {
    /// TSK-565 : la comparaison est insensible à la casse. Les balises XML
    /// arrivent en casse propre, mais le même type peut venir de `CreateFrame`
    /// côté Lua, où la casse dépend de l'appelant. Une correspondance en casse
    /// exacte renvoyait alors `None`, et l'appelant retombait sur `Frame` —
    /// c'est-à-dire un type plausible mais faux, silencieusement : tous les
    /// boutons de la barre d'action Lua devenaient des cadres inertes.
    pub fn from_tag(tag: &str) -> Option<Self> {
        Some(match tag.to_ascii_lowercase().as_str() {
            "frame" => Self::Frame,
            "button" => Self::Button,
            "checkbutton" => Self::CheckButton,
            "statusbar" => Self::StatusBar,
            "texture" => Self::Texture,
            "fontstring" => Self::FontString,
            "editbox" => Self::EditBox,
            "scrollframe" => Self::ScrollFrame,
            "slider" => Self::Slider,
            "model" => Self::Model,
            "playermodel" => Self::PlayerModel,
            "dressupmodel" => Self::DressUpModel,
            "minimap" => Self::Minimap,
            "cooldown" => Self::Cooldown,
            "gametooltip" => Self::GameTooltip,
            "simplehtml" => Self::SimpleHTML,
            "messageframe" => Self::MessageFrame,
            "scrollingmessageframe" => Self::ScrollingMessageFrame,
            _ => return None,
        })
    }
}

/// Point d'ancrage topologique WoW (9 positions cardinales officielles de `SetPoint`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AnchorPoint {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl AnchorPoint {
    #[allow(clippy::should_implement_trait)] // TSK-1417 : rend une Option (pas FromStr) ; nom garde pour les appelants
    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s {
            "TOPLEFT" => Self::TopLeft,
            "TOP" => Self::Top,
            "TOPRIGHT" => Self::TopRight,
            "LEFT" => Self::Left,
            "CENTER" => Self::Center,
            "RIGHT" => Self::Right,
            "BOTTOMLEFT" => Self::BottomLeft,
            "BOTTOM" => Self::Bottom,
            "BOTTOMRIGHT" => Self::BottomRight,
            _ => return None,
        })
    }

    /// Fraction (fx, fy) du point dans le rectangle englobant, repère WoW (Y vers le haut,
    /// origine bas-gauche) : fy=1 = bord haut, fy=0 = bord bas.
    pub fn fraction(self) -> (f32, f32) {
        match self {
            Self::TopLeft => (0.0, 1.0),
            Self::Top => (0.5, 1.0),
            Self::TopRight => (1.0, 1.0),
            Self::Left => (0.0, 0.5),
            Self::Center => (0.5, 0.5),
            Self::Right => (1.0, 0.5),
            Self::BottomLeft => (0.0, 0.0),
            Self::Bottom => (0.5, 0.0),
            Self::BottomRight => (1.0, 0.0),
        }
    }
}

/// Une entrée `<Anchor>` : point de ce widget ancré sur le point d'un autre widget
/// (ou du parent si `relative_to` est `None`), avec décalage en pixels.
#[derive(Debug, Clone)]
pub struct Anchor {
    pub point: AnchorPoint,
    pub relative_to: Option<String>,
    pub relative_point: AnchorPoint,
    pub offset_x: f32,
    pub offset_y: f32,
}

/// Ordre d'empilement des couches d'interface (`FrameStrata`), du plus bas au plus haut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum FrameStrata {
    /// TSK-692 : couche de `WorldFrame` (plaques de nom), sous toute
    /// l'interface de `UIParent`, comme dans le client.
    World,
    Background,
    Low,
    #[default]
    Medium,
    High,
    Dialog,
    FullscreenLow,
    Fullscreen,
    /// Strate des listes deroulantes (`DropDownList1`) et des fenetres
    /// modales du client, entre `FULLSCREEN` et `TOOLTIP`.
    FullscreenDialog,
    Tooltip,
}

impl FrameStrata {
    #[allow(clippy::should_implement_trait)] // TSK-1417 : rend une Option (pas FromStr) ; nom garde pour les appelants
    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s {
            "WORLD" => Self::World,
            "BACKGROUND" => Self::Background,
            "LOW" => Self::Low,
            "MEDIUM" => Self::Medium,
            "HIGH" => Self::High,
            "DIALOG" => Self::Dialog,
            "FULLSCREEN_LOW" => Self::FullscreenLow,
            "FULLSCREEN" => Self::Fullscreen,
            "FULLSCREEN_DIALOG" => Self::FullscreenDialog,
            "TOOLTIP" => Self::Tooltip,
            _ => return None,
        })
    }
}

/// Rectangle résolu en espace écran, repère WoW (Y vers le haut, origine bas-gauche).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn point_at(&self, point: AnchorPoint) -> (f32, f32) {
        let (fx, fy) = point.fraction();
        (self.x + fx * self.w, self.y + fy * self.h)
    }
}

/// TSK-630 -- le fond bordé d'un cadre (`<Backdrop>` du FrameXML, `SetBackdrop`
/// côté Lua), d'où vient l'aspect « panneau » de presque toute l'interface
/// d'origine : l'infobulle, les listes déroulantes, les boîtes de dialogue.
///
/// Le fichier de bordure n'est pas une image de bordure : c'est une **bande de
/// huit tuiles carrées**, mesurée sur l'art par la référence WoWee —
/// `UI-Tooltip-Border` fait 128x16, `UI-DialogBox-Border` 256x32, huit tuiles
/// de large dans les deux cas. Dans l'ordre : gauche, droite, haut, bas, puis
/// les quatre coins. Les tuiles 2 et 3 sont les bords horizontaux **rangés sur
/// le flanc** ; dessinées telles quelles, elles mettent une rangée de traits
/// verticaux en haut et en bas de chaque infobulle.
#[derive(Debug, Clone, PartialEq)]
pub struct Backdrop {
    pub bg_file: Option<String>,
    pub edge_file: Option<String>,
    /// Le fond se répète à sa taille d'origine au lieu de s'étirer : c'est la
    /// différence entre un mur de pierre et une traînée.
    pub tile: bool,
    pub tile_size: f32,
    pub edge_size: f32,
    /// Marges (gauche, droite, haut, bas) : le fond rentre d'autant, ce qui
    /// l'empêche de transparaître sous la bordure dessinée par-dessus.
    pub insets: (f32, f32, f32, f32),
    pub color: Option<(f32, f32, f32, f32)>,
    pub border_color: Option<(f32, f32, f32, f32)>,
}

/// Un morceau de fond à dessiner : un rectangle, et la tuile de la bande d'où
/// il sort. `centre` est relatif au centre du cadre, en pixels écran.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MorceauDeBordure {
    /// Indice dans la bande de huit (0=gauche, 1=droite, 2=haut, 3=bas,
    /// 4=coin haut-gauche, 5=haut-droit, 6=bas-gauche, 7=bas-droit).
    pub tuile: usize,
    pub centre: (f32, f32),
    pub taille: (f32, f32),
    /// Le morceau doit être posé d'un quart de tour : c'est le cas des bords
    /// haut et bas, rangés sur le flanc dans le fichier.
    pub quart_de_tour: bool,
}

/// TSK-630 -- découpe la bordure d'un cadre en morceaux carrés, comme le fait
/// le client : les bords sont **carrelés** à la taille d'origine de la tuile,
/// pas étirés, et les coins passent par-dessus les bords pour n'être jamais
/// rognés par eux.
///
/// `taille` est celle du cadre, `bordure` la taille d'une tuile. Le nombre de
/// tuiles est plafonné : une bordure se carrelle tous les seize pixels, donc un
/// cadre large comme l'écran en demanderait des centaines pour ne rien dire de
/// plus. Au-delà du plafond, le reste est étiré — indiscernable à cette
/// longueur.
pub fn morceaux_de_bordure(taille: (f32, f32), bordure: f32) -> Vec<MorceauDeBordure> {
    const MAX_TUILES: f32 = 64.0;
    let (l, h) = taille;
    if bordure <= 0.0 || l <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    // La bordure ne peut pas être plus épaisse que la moitié du cadre, sinon
    // les deux côtés se chevauchent et le centre passe en négatif.
    let e = bordure.min(l * 0.5).min(h * 0.5);
    let mut morceaux = Vec::new();

    // Une course de tuiles le long d'un côté. `debut` est la coordonnée du
    // début de la course sur l'axe qu'elle suit, `fixe` celle de l'autre axe.
    let mut course = |tuile: usize, portee: f32, vertical: bool, fixe: f32, debut: f32| {
        if portee <= 0.0 {
            return;
        }
        let mut pas = e;
        if pas > 0.0 && portee / pas > MAX_TUILES {
            pas = portee / MAX_TUILES;
        }
        let nombre = (portee / pas).ceil() as i32;
        for i in 0..nombre {
            let a = i as f32 * pas;
            // La dernière tuile est coupée court plutôt que de déborder.
            let longueur = pas.min(portee - a);
            let milieu = debut + a + longueur * 0.5;
            if vertical {
                morceaux.push(MorceauDeBordure {
                    tuile,
                    centre: (fixe, milieu),
                    taille: (e, longueur),
                    quart_de_tour: false,
                });
            } else {
                morceaux.push(MorceauDeBordure {
                    tuile,
                    centre: (milieu, fixe),
                    taille: (longueur, e),
                    quart_de_tour: true,
                });
            }
        }
    };

    // Coordonnées relatives au centre du cadre, y vers le haut comme à l'écran.
    let (x0, x1) = (-l * 0.5, l * 0.5);
    let (y0, y1) = (-h * 0.5, h * 0.5);
    course(0, h - 2.0 * e, true, x0 + e * 0.5, y0 + e); // gauche
    course(1, h - 2.0 * e, true, x1 - e * 0.5, y0 + e); // droite
    course(2, l - 2.0 * e, false, y1 - e * 0.5, x0 + e); // haut
    course(3, l - 2.0 * e, false, y0 + e * 0.5, x0 + e); // bas

    // Les coins après les bords, donc dessinés par-dessus.
    for (tuile, cx, cy) in [
        (4, x0 + e * 0.5, y1 - e * 0.5),
        (5, x1 - e * 0.5, y1 - e * 0.5),
        (6, x0 + e * 0.5, y0 + e * 0.5),
        (7, x1 - e * 0.5, y0 + e * 0.5),
    ] {
        morceaux.push(MorceauDeBordure {
            tuile,
            centre: (cx, cy),
            taille: (e, e),
            quart_de_tour: false,
        });
    }

    morceaux
}

/// TSK-630 -- le rectangle du fond : le cadre, rentré de ses marges. Rend
/// `None` si les marges le referment, ce qui arrive sur un cadre plus petit
/// que sa propre bordure.
pub fn rectangle_du_fond(
    taille: (f32, f32),
    insets: (f32, f32, f32, f32),
) -> Option<((f32, f32), (f32, f32))> {
    let (l, h) = taille;
    let (gauche, droite, haut, bas) = insets;
    let largeur = l - gauche - droite;
    let hauteur = h - haut - bas;
    if largeur <= 0.0 || hauteur <= 0.0 {
        return None;
    }
    // Le centre se décale si les marges ne sont pas symétriques.
    let cx = (gauche - droite) * 0.5;
    let cy = (bas - haut) * 0.5;
    Some(((cx, cy), (largeur, hauteur)))
}

/// Un nœud de l'arbre de widgets, résolu (templates fusionnés, `$parent` substitué).
#[derive(Debug, Clone, Default)]
pub struct WidgetNode {
    pub name: String,
    pub kind: Option<WidgetKind>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub anchors: Vec<Anchor>,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub strata: FrameStrata,
    pub level: i32,
    /// Calque de dessin d'une région à l'intérieur de son cadre, façon FrameXML
    /// `<Layer level="...">` : BACKGROUND=0, BORDER=1, ARTWORK=2, OVERLAY=3,
    /// HIGHLIGHT=4. Les cadres restent à 0. Sans ce troisième axe, toutes les
    /// régions d'un même cadre partagent exactement la même profondeur et leur
    /// ordre de dessin se décide au hasard de l'insertion : l'icône d'un objet
    /// (BORDER) passait sous le fond de sa case, d'où des cases de sac noires
    /// alors que l'arène portait la bonne texture (TSK-587).
    pub draw_layer: i32,
    pub visible: bool,
    pub movable: bool,
    /// TSK-615 : le cadre accepte-t-il la souris (`EnableMouse`) ? Dans le
    /// client, un cadre purement decoratif laisse passer le clic vers ce
    /// qu'il recouvre ; `MainMenuBarOverlayFrame` couvre toute la barre
    /// d'action et captait chacun de ses clics.
    pub mouse_enabled: bool,
    pub texture_file: Option<String>,
    /// (left, right, top, bottom) en coordonnées UV [0,1], convention FrameXML `TexCoords`.
    pub tex_coords: Option<(f32, f32, f32, f32)>,
    /// TSK-1291 : decoupe transposee de `SetTexCoord` a huit valeurs (bords haut et bas d'un backdrop 4.4) : la
    /// portion `tex_coords` est dessinee tournee d'un quart de tour dans le sens horaire.
    pub tex_rot90: bool,
    /// Fusion (`alphaMode` / `SetBlendMode`) : `Some("ADD")` pour les lueurs.
    pub blend_mode: Option<String>,
    /// Découpage en 9-patch (attribut non-Blizzard `sliceBorder`, en pixels de la texture
    /// source) : évite l'étirement disgracieux des texture-backdrops de boutons
    /// (`UI-Panel-Button-Up`...) sur des largeurs arbitraires -- les coins restent nets,
    /// seul le centre est étiré (TSK-468, lot 2).
    pub slice_border: Option<f32>,
    /// Font size in logical pixels; independent from the text layout box height.
    pub font_size: Option<f32>,
    /// TSK-706 (C) : fichier de police du client (`Fonts\\ARIALN.TTF`), tel que
    /// pose par `SetFont`/l'objet de police. `None` : Friz Quadrata.
    pub font_file: Option<String>,
    pub text: Option<String>,
    pub scripts: HashMap<String, String>,
    /// `EditBox password="true"` : masque le texte affiché (points) sans altérer
    /// le contenu réel stocké dans `text`.
    pub is_password: bool,
    /// Couleur RGBA [0,1] issue d'une balise `<Color r=".." g=".." b=".." a=".."/>`.
    pub color: Option<(f32, f32, f32, f32)>,
    /// Alignement horizontal ("LEFT", "CENTER", "RIGHT") pour FontString (attribut `justifyH`).
    pub justify_h: Option<String>,
    /// Alignement vertical ("TOP", "MIDDLE", "BOTTOM") pour FontString (attribut `justifyV`).
    pub justify_v: Option<String>,
    /// Fraction de remplissage [0,1] d'un `WidgetKind::StatusBar` (ex. barre de vie/mana).
    /// Jamais fixée par le XML statique -- pilotée à l'exécution par le consommateur
    /// (cf. `gui_widget_sync::set_value`), comme `text` pour un `FontString`.
    pub value: Option<f32>,
    /// TSK-630 -- le fond bordé, s'il y en a un. Absent sur l'immense majorité
    /// des cadres : un fond posé par défaut peindrait un aplat blanc partout.
    pub backdrop: Option<Backdrop>,
    /// TSK-544 -- ce cadre est l'enfant defilant (`SetScrollChild`) de son
    /// parent `ScrollFrame` : lui et toute sa descendance sont decoupes a la
    /// fenetre du parent. Les autres enfants du `ScrollFrame` (sa barre de
    /// defilement) ne le sont pas : ils sont poses a cote de la fenetre.
    pub enfant_defilant: bool,
    /// TSK-544 -- defilement vertical d'un `ScrollFrame` (`SetVerticalScroll`),
    /// en pixels : l'enfant defilant remonte d'autant.
    pub defilement_vertical: f32,
    /// TSK-544 -- curseur (`<ThumbTexture>`) d'un `Slider` vertical : position
    /// dans [0,1] le long de la glissiere, 0 en haut (valeur minimale). Le
    /// XML ne lui donne pas d'ancre : c'est la glissiere qui le place.
    pub fraction_curseur: Option<f32>,
    /// TSK-573 -- bouton qui n'accepte pas le clic gauche (`RegisterForClicks`
    /// sans `LeftButton*`) : un appui gauche le traverse jusqu'au cadre
    /// deplacable qui le porte.
    pub sans_clic_gauche: bool,
    /// TSK-1182 -- `SetWordWrap(false)` : le texte reste sur une ligne, meme si sa largeur imposee
    /// est un peu plus etroite que le rendu (libelle des sous-titres de Spoken coupe en deux).
    pub sans_retour_a_la_ligne: bool,
    /// TSK-1358 -- `SetPortraitToTexture` : l'image est dessinee dans un disque (coins transparents), comme les
    /// icones de portrait du client.
    pub portrait_rond: bool,
    /// TSK-1408 -- `SetClipsChildren(true)` / `clipChildren` : les descendants sont coupes au rectangle du cadre.
    pub decoupe_ses_enfants: bool,
}

/// TSK-929 : decoupe un texte FrameXML en segments colores : `|cAARRGGBB` ouvre
/// une couleur (RGBA en [0,1]), `|r` la ferme. Les autres codes sont retires de
/// chaque segment par `strip_wow_escape_codes`. Un texte sans couleur donne un
/// seul segment sans couleur ; les segments vides sont omis.
pub fn segments_colores(input: &str) -> Vec<(String, Option<[f32; 4]>)> {
    let mut segments: Vec<(String, Option<[f32; 4]>)> = Vec::new();
    let mut courant = String::new();
    let mut couleur: Option<[f32; 4]> = None;
    let pousser = |segments: &mut Vec<(String, Option<[f32; 4]>)>, brut: &mut String, c: Option<[f32; 4]>| {
        if !brut.is_empty() {
            let propre = strip_wow_escape_codes(brut);
            if !propre.is_empty() {
                segments.push((propre, c));
            }
            brut.clear();
        }
    };
    let octets: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < octets.len() {
        let c = octets[i];
        if c == '|' && i + 1 < octets.len() {
            let suivant = octets[i + 1];
            if (suivant == 'c' || suivant == 'C') && i + 10 <= octets.len() {
                let hex: String = octets[i + 2..i + 10].iter().collect();
                if hex.chars().all(|h| h.is_ascii_hexdigit()) {
                    let v = u32::from_str_radix(&hex, 16).unwrap_or(0xFFFF_FFFF);
                    pousser(&mut segments, &mut courant, couleur);
                    couleur = Some([
                        ((v >> 16) & 0xFF) as f32 / 255.0,
                        ((v >> 8) & 0xFF) as f32 / 255.0,
                        (v & 0xFF) as f32 / 255.0,
                        ((v >> 24) & 0xFF) as f32 / 255.0,
                    ]);
                    i += 10;
                    continue;
                }
            }
            if suivant == 'r' || suivant == 'R' {
                pousser(&mut segments, &mut courant, couleur);
                couleur = None;
                i += 2;
                continue;
            }
            if suivant == '|' {
                courant.push('|');
                i += 2;
                continue;
            }
        }
        courant.push(c);
        i += 1;
    }
    pousser(&mut segments, &mut courant, couleur);
    segments
}

/// TSK-929 : un lien `|Hcible|htexte|h` du texte brut, repere par ses indices dans le texte
/// *visible* (celui de `strip_wow_escape_codes`), pour retrouver le lien sous un clic.
#[derive(Debug, Clone, PartialEq)]
pub struct LienDuTexte {
    pub cible: String,
    pub texte: String,
    /// Indices visibles [debut, fin).
    pub debut: usize,
    pub fin: usize,
}

/// TSK-929 : les liens d'un texte brut, avec leur position dans le texte visible. Suit les
/// memes regles que `strip_wow_escape_codes` (couleurs et `|T...|t` retires, `||` -> `|`).
pub fn liens_du_texte(brut: &str) -> Vec<LienDuTexte> {
    let c: Vec<char> = brut.chars().collect();
    let mut liens = Vec::new();
    let mut i = 0;
    let mut visible = 0usize;
    let mut lien_en_cours: Option<(String, usize, String)> = None;
    while i < c.len() {
        if c[i] == '|' && i + 1 < c.len() {
            match c[i + 1] {
                'c' | 'C' if i + 10 <= c.len() && c[i + 2..i + 10].iter().all(|h| h.is_ascii_hexdigit()) => {
                    i += 10;
                    continue;
                }
                'r' | 'R' => {
                    i += 2;
                    continue;
                }
                '|' => {
                    if let Some((_, _, t)) = lien_en_cours.as_mut() {
                        t.push('|');
                    }
                    visible += 1;
                    i += 2;
                    continue;
                }
                'T' => {
                    let fin = c[i + 2..].iter().position(|ch| *ch == '|').map(|p| i + 2 + p);
                    match fin {
                        Some(f) if f + 1 < c.len() && c[f + 1] == 't' => {
                            i = f + 2;
                            continue;
                        }
                        _ => {}
                    }
                }
                'H' => {
                    let fin = c[i + 2..].iter().position(|ch| *ch == '|').map(|p| i + 2 + p);
                    if let Some(f) = fin {
                        if f + 1 < c.len() && c[f + 1] == 'h' {
                            let cible: String = c[i + 2..f].iter().collect();
                            lien_en_cours = Some((cible, visible, String::new()));
                            i = f + 2;
                            continue;
                        }
                    }
                }
                'h' => {
                    if let Some((cible, debut, texte)) = lien_en_cours.take() {
                        liens.push(LienDuTexte { cible, texte, debut, fin: visible });
                    }
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        if let Some((_, _, t)) = lien_en_cours.as_mut() {
            t.push(c[i]);
        }
        visible += 1;
        i += 1;
    }
    liens
}

/// TSK-929 : le lien qui couvre l'indice visible `index`, s'il y en a un.
pub fn lien_a_l_index_visible(brut: &str, index: usize) -> Option<LienDuTexte> {
    liens_du_texte(brut).into_iter().find(|l| l.debut <= index && index < l.fin)
}

/// TSK-929 : l'icone `|Tchemin:hauteur[:largeur]...|t` qui ouvre un texte (la forme courante du
/// chat et des infobulles) : chemin, largeur et hauteur en unites d'interface.
pub fn icone_en_tete(brut: &str) -> Option<(String, f32, f32)> {
    let reste = brut.trim_start().strip_prefix("|T")?;
    let fin = reste.find("|t")?;
    let mut champs = reste[..fin].split(':');
    let chemin = champs.next()?.trim();
    if chemin.is_empty() {
        return None;
    }
    let hauteur = champs.next().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| *v > 0.0).unwrap_or(14.0);
    let largeur = champs.next().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| *v > 0.0).unwrap_or(hauteur);
    Some((chemin.to_string(), largeur, hauteur))
}

/// Supprime les séquences d'échappement FrameXML de WoW (|cXXXXXXXX, |r, |H...|h, |T...|t, ||).
pub fn strip_wow_escape_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '|' {
            match chars.peek() {
                Some('c') | Some('C') => {
                    chars.next();
                    for _ in 0..8 {
                        if chars.peek().map(|ch| ch.is_ascii_hexdigit()).unwrap_or(false) {
                            chars.next();
                        } else {
                            break;
                        }
                    }
                }
                Some('r') | Some('R') => {
                    chars.next();
                }
                // `|Hcible|htexte|h` : la cible du lien est sautee, le texte
                // reste, et le `|h` fermant ne retire que lui-meme. Les
                // traiter pareil faisait du `|h` fermant le debut d'un second
                // saut, qui mangeait le texte jusqu'au lien suivant (journal
                // de combat, TSK-675).
                Some('H') => {
                    chars.next();
                    while let Some(inner) = chars.next() {
                        if inner == '|' && chars.peek() == Some(&'h') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('h') => {
                    chars.next();
                }
                Some('T') | Some('t') => {
                    chars.next();
                    while let Some(inner) = chars.next() {
                        if inner == '|' && chars.peek().map(|ch| *ch == 't' || *ch == 'T').unwrap_or(false) {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('|') => {
                    chars.next();
                    out.push('|');
                }
                // `|n` : saut de ligne (STABLE_PET_INFO_TEXT, TSK-807).
                Some('n') | Some('N') => {
                    chars.next();
                    out.push('\n');
                }
                // TSK-1352 : `|2 mot` -- article elide du francais : « d'» devant une voyelle (ou un h muet), « de »
                // sinon (`AUCTION_TITLE` : « Ventes aux enchères |2 %s »).
                Some('2') => {
                    chars.next();
                    if chars.peek() == Some(&' ') {
                        chars.next();
                    }
                    let voyelle = chars.peek().is_some_and(|c| "aeiouyhAEIOUYHàâäéèêëîïôöûüÀÂÄÉÈÊËÎÏÔÖÛÜ".contains(*c));
                    out.push_str(if voyelle { "d'" } else { "de " });
                }
                // TSK-779 : `|4singulier:pluriel;` -- la forme depend du dernier
                // nombre ecrit avant (« 1 |4jour:jours; »), comme le client.
                Some('4') => {
                    chars.next();
                    let mut formes = String::new();
                    for inner in chars.by_ref() {
                        if inner == ';' {
                            break;
                        }
                        formes.push(inner);
                    }
                    let nombre: String = out
                        .chars()
                        .rev()
                        .skip_while(|c| !c.is_ascii_digit())
                        .take_while(|c| c.is_ascii_digit())
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    let mut choix = formes.split(':');
                    let singulier = choix.next().unwrap_or("");
                    let pluriel = choix.next().unwrap_or(singulier);
                    out.push_str(if nombre == "1" { singulier } else { pluriel });
                }
                _ => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests_liens_du_texte {
    use super::*;

    #[test]
    fn tsk1352_l_article_elide_du_francais() {
        assert_eq!(strip_wow_escape_codes("Ventes aux enchères |2 Questqa"), "Ventes aux enchères de Questqa");
        assert_eq!(strip_wow_escape_codes("Ventes aux enchères |2 Aria"), "Ventes aux enchères d'Aria");
        assert_eq!(strip_wow_escape_codes("Sac |2 Écorche"), "Sac d'Écorche");
    }

    #[test]
    fn les_liens_sont_reperes_dans_le_texte_visible() {
        let brut = "|cffffffffAria|r dit : |cff9d9d9d|Hitem:2589:0:0:0:0:0:0:0:80|h[Linen Cloth]|h|r et |Hspell:133|h[Fireball]|h";
        let visible = strip_wow_escape_codes(brut);
        let liens = liens_du_texte(brut);
        assert_eq!(liens.len(), 2);
        assert_eq!(liens[0].cible, "item:2589:0:0:0:0:0:0:0:80");
        assert_eq!(liens[0].texte, "[Linen Cloth]");
        assert_eq!(&visible[liens[0].debut..liens[0].fin], "[Linen Cloth]");
        assert_eq!(&visible[liens[1].debut..liens[1].fin], "[Fireball]");
        assert_eq!(lien_a_l_index_visible(brut, liens[0].debut + 3).map(|l| l.cible), Some("item:2589:0:0:0:0:0:0:0:80".into()));
        assert!(lien_a_l_index_visible(brut, 0).is_none());
        assert!(lien_a_l_index_visible(brut, liens[0].fin).is_none());
    }

    #[test]
    fn l_icone_en_tete_est_lue_et_le_reste_ignore() {
        assert_eq!(icone_en_tete("|TInterface\\Icons\\INV_Misc_Bag_08:16:16|t Sac"), Some(("Interface\\Icons\\INV_Misc_Bag_08".into(), 16.0, 16.0)));
        assert_eq!(icone_en_tete("|TInterface\\Icons\\X:0|t").map(|i| i.1), Some(14.0));
        assert!(icone_en_tete("Sans icone |TInterface\\Icons\\X:16|t").is_none());
        assert!(icone_en_tete("|T|t").is_none());
    }
}

#[cfg(test)]
mod tests_segments_colores {
    use super::segments_colores;

    #[test]
    fn un_nom_colore_par_classe_garde_sa_couleur_et_le_reste_n_en_a_pas() {
        let s = segments_colores("|cffff7d0aAria|r dit : |Hitem:1|h[Epee]|h");
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].0, "Aria");
        let c = s[0].1.unwrap();
        assert!((c[0] - 1.0).abs() < 1e-3 && (c[1] - 125.0 / 255.0).abs() < 1e-3 && (c[3] - 1.0).abs() < 1e-3);
        assert_eq!((s[1].0.as_str(), s[1].1), (" dit : [Epee]", None));
    }

    #[test]
    fn un_texte_sans_couleur_est_un_seul_segment() {
        assert_eq!(segments_colores("Bonjour ||| monde"), vec![("Bonjour | monde".to_string(), None)]);
        assert!(segments_colores("").is_empty());
    }
}

#[cfg(test)]
mod tests_echappements_pluriel {
    use super::strip_wow_escape_codes;

    #[test]
    fn la_forme_suit_le_nombre_qui_precede() {
        assert_eq!(strip_wow_escape_codes("1 |4day:days;, 16 |4hour:hours;"), "1 day, 16 hours");
        assert_eq!(strip_wow_escape_codes("0 |4Person:People; Found"), "0 People Found");
        assert_eq!(strip_wow_escape_codes("|cffffffff1|r |4Person:People;"), "1 Person");
    }
}

impl WidgetNode {
    pub fn resolved_font_size(&self) -> f32 {
        self.font_size.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(13.0)
    }

    /// Largeur moyenne estimee d'un caractere, en pixels. Le 0,55 historique
    /// (Friz Quadrata) est garde ; les autres polices du client y sont
    /// ramenees par le rapport de leurs largeurs moyennes mesurees (TSK-706 :
    /// Friz 0,457, Arial Narrow 0,356, Morpheus 0,420, Skurri 0,374 em).
    /// Meme table que `rapport_de_largeur` (quest3d-lua, lignes du chat).
    pub fn largeur_par_caractere(&self) -> f32 {
        let nom = self
            .font_file
            .as_deref()
            .map(|f| f.rsplit(['\\', '/']).next().unwrap_or(f).to_ascii_lowercase())
            .unwrap_or_default();
        let rapport = match nom.as_str() {
            "arialn.ttf" => 0.356 / 0.457,
            "morpheus.ttf" => 0.420 / 0.457,
            "skurri.ttf" => 0.374 / 0.457,
            _ => 1.0,
        };
        self.resolved_font_size() * 0.55 * rapport
    }

    /// TSK-640 : Dimension intrinsèque d'un FontString (sans largeur/hauteur explicites dans le XML/Lua).
    /// Permet de calculer un bord droit réel pour les ancrages relatifs (ex: `SkillRankFrameXSkillRank` ancré à droite du nom).
    pub fn intrinsic_text_size(&self) -> Option<(f32, f32)> {
        if self.kind == Some(WidgetKind::FontString) {
            if let Some(text) = &self.text {
                if !text.is_empty() {
                    let clean = strip_wow_escape_codes(text);
                    let font_size = self.resolved_font_size();
                    let char_count = clean.chars().count();
                    let w = (char_count as f32) * self.largeur_par_caractere();
                    let h = font_size * 1.1;
                    return Some((w.max(1.0), h.max(1.0)));
                }
            }
        }
        None
    }

    /// TSK-653 : hauteur d'un `FontString` dont le XML fixe la largeur et laisse
    /// la hauteur libre (`<AbsDimension x="280" y="0"/>`, la façon idiomatique du
    /// FrameXML de dire « enroule à cette largeur »). Le texte occupe alors
    /// autant de lignes qu'il en faut, et le client en tire la hauteur.
    ///
    /// Sans cela le rectangle reste haut d'une ligne pendant que le rendu en
    /// dessine trois : tout voisin ancré sous ce texte lui remonte dessus.
    /// Ne s'applique qu'aux `FontString` de largeur explicite — les autres cas
    /// (sans largeur, sans ancre) obéissent à d'autres règles, cf. TSK-640/642.
    pub fn hauteur_enroulee(&self, largeur: f32) -> Option<f32> {
        if self.kind != Some(WidgetKind::FontString) || largeur <= 0.0 {
            return None;
        }
        let text = self.text.as_ref()?;
        if text.is_empty() {
            return None;
        }
        let clean = strip_wow_escape_codes(text);
        let font_size = self.resolved_font_size();
        let largeur_par_caractere = self.largeur_par_caractere();
        let lignes: usize = clean
            .split('\n')
            .map(|ligne| {
                let l = (ligne.chars().count() as f32) * largeur_par_caractere;
                ((l / largeur).ceil() as usize).max(1)
            })
            .sum();
        Some((lignes as f32) * font_size * 1.1)
    }

    pub fn new(name: impl Into<String>, kind: Option<WidgetKind>) -> Self {
        Self {
            name: name.into(),
            kind,
            visible: true,
            movable: false,
            mouse_enabled: false,
            ..Default::default()
        }
    }
}


/// Arène de widgets : stockage par index stable + lookup par nom, pour la résolution
/// d'ancres arbitraires (le nom d'un widget déjà instancié n'importe où dans l'arbre).
#[derive(Debug, Clone, Default)]
pub struct WidgetArena {
    pub nodes: Vec<WidgetNode>,
    pub by_name: HashMap<String, usize>,
    pub roots: Vec<usize>,
}

impl WidgetArena {
    pub fn push(&mut self, node: WidgetNode) -> usize {
        let idx = self.nodes.len();
        if !node.name.is_empty() {
            self.by_name.insert(node.name.clone(), idx);
        }
        self.nodes.push(node);
        idx
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    /// Vérifie si un widget et tous ses ancêtres dans la hiérarchie sont visibles.
    pub fn is_visible(&self, mut idx: usize) -> bool {
        while let Some(node) = self.nodes.get(idx) {
            if !node.visible {
                return false;
            }
            match node.parent {
                Some(p) => idx = p,
                None => break,
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_point_fraction_matches_wow_screen_convention() {
        assert_eq!(AnchorPoint::TopLeft.fraction(), (0.0, 1.0));
        assert_eq!(AnchorPoint::BottomRight.fraction(), (1.0, 0.0));
        assert_eq!(AnchorPoint::Center.fraction(), (0.5, 0.5));
    }

    #[test]
    fn frame_strata_orders_background_below_tooltip() {
        assert!(FrameStrata::Background < FrameStrata::Tooltip);
        assert!(FrameStrata::Medium < FrameStrata::Dialog);
    }

    /// TSK-692 -- les plaques de nom passent sous toute l'interface.
    #[test]
    fn la_couche_du_monde_passe_sous_l_interface() {
        assert!(FrameStrata::from_str("WORLD").unwrap() < FrameStrata::Background);
    }

    /// TSK-595/TSK-696 -- `DropDownList1` est en `FULLSCREEN_DIALOG` : lue
    /// inconnue, la strate retombait sous le panneau video (`HIGH`) et les
    /// boutons 9 a 26 du menu des resolutions passaient derriere lui.
    #[test]
    fn la_strate_des_listes_deroulantes_passe_au_dessus_des_panneaux() {
        let s = FrameStrata::from_str("FULLSCREEN_DIALOG").expect("strate du client");
        assert!(s > FrameStrata::Fullscreen && s > FrameStrata::High);
        assert!(s < FrameStrata::Tooltip);
    }

    #[test]
    fn widget_arena_lookup_by_name() {
        let mut arena = WidgetArena::default();
        let idx = arena.push(WidgetNode::new("CharacterFrame", Some(WidgetKind::Frame)));
        assert_eq!(arena.find("CharacterFrame"), Some(idx));
        assert_eq!(arena.find("Missing"), None);
    }
}

#[cfg(test)]
mod tsk706_largeur_des_polices {
    use super::*;

    /// Arial Narrow est plus etroite que Friz : un meme texte enroule a la
    /// meme largeur prend moins de rangees ; sans police, rien ne change.
    #[test]
    fn une_police_etroite_prend_moins_de_rangees() {
        let texte = "Ligne 40 : ".to_string() + &"texte long pour tester le retour a la ligne ".repeat(3);
        let mut friz = WidgetNode { kind: Some(WidgetKind::FontString), font_size: Some(14.0), text: Some(texte), ..Default::default() };
        let mut narrow = friz.clone();
        narrow.font_file = Some("Fonts\\ARIALN.TTF".into());
        assert_eq!(friz.hauteur_enroulee(430.0), Some(3.0 * 14.0 * 1.1));
        assert_eq!(narrow.hauteur_enroulee(430.0), Some(2.0 * 14.0 * 1.1));
        friz.font_file = Some("Fonts\\FRIZQT__.TTF".into());
        assert_eq!(friz.hauteur_enroulee(430.0), Some(3.0 * 14.0 * 1.1));
    }
}

#[cfg(test)]
mod font_size_regression_tests {
    use super::*;
    #[test]
    fn text_box_height_does_not_enlarge_font() {
        let mut node = WidgetNode {
            height: Some(28.0),
            ..Default::default()
        };
        assert_eq!(node.resolved_font_size(), 13.0);
        node.font_size = Some(12.0);
        node.height = Some(80.0);
        assert_eq!(node.resolved_font_size(), 12.0);
        node.font_size = Some(f32::NAN);
        assert_eq!(node.resolved_font_size(), 13.0);
    }
}

#[cfg(test)]
mod from_tag_case_tests {
    use super::*;

    /// TSK-565 : `CreateFrame` côté Lua livrait `"CHECKBUTTON"`. La
    /// correspondance en casse exacte renvoyait `None`, et l'hôte repliait sur
    /// `Frame` — un type faux mais plausible, donc invisible : `ActionButton1`
    /// cessait d'être interactif sans qu'aucune erreur ne soit levée.
    #[test]
    fn from_tag_ignores_case() {
        assert_eq!(WidgetKind::from_tag("CheckButton"), Some(WidgetKind::CheckButton));
        assert_eq!(WidgetKind::from_tag("CHECKBUTTON"), Some(WidgetKind::CheckButton));
        assert_eq!(WidgetKind::from_tag("checkbutton"), Some(WidgetKind::CheckButton));
        assert_eq!(WidgetKind::from_tag("BUTTON"), Some(WidgetKind::Button));
        assert_eq!(WidgetKind::from_tag("EDITBOX"), Some(WidgetKind::EditBox));
        assert_eq!(WidgetKind::from_tag("SCROLLINGMESSAGEFRAME"), Some(WidgetKind::ScrollingMessageFrame));
    }

    /// Un type inconnu doit rester inconnu : c'est `None` qui permet à
    /// l'appelant de distinguer « type non reconnu » de « cadre ordinaire ».
    #[test]
    fn from_tag_still_rejects_unknown_tags() {
        assert_eq!(WidgetKind::from_tag("NotAWidget"), None);
        assert_eq!(WidgetKind::from_tag(""), None);
    }
}

/// TSK-630 -- la geometrie du fond borde. Mesuree ici plutot qu'a l'ecran :
/// une bordure mal decoupee ne se voit qu'en regardant de tres pres une
/// capture, alors qu'elle se compte exactement.
#[cfg(test)]
mod tsk630_geometrie_du_fond {
    use super::*;

    /// La bordure d'une infobulle : 16 pixels, comme `UI-Tooltip-Border`.
    const E: f32 = 16.0;

    fn tuiles(morceaux: &[MorceauDeBordure], tuile: usize) -> Vec<MorceauDeBordure> {
        morceaux.iter().copied().filter(|m| m.tuile == tuile).collect()
    }

    #[test]
    fn les_quatre_coins_sont_la_une_fois_chacun() {
        let morceaux = morceaux_de_bordure((200.0, 100.0), E);
        for coin in 4..=7 {
            assert_eq!(tuiles(&morceaux, coin).len(), 1, "coin {coin}");
        }
    }

    /// Les coins viennent apres les bords dans la liste, donc sont dessines
    /// par-dessus : un coin rogne par la course qu'il rencontre laisse une
    /// encoche a chaque angle.
    #[test]
    fn les_coins_passent_apres_les_bords() {
        let morceaux = morceaux_de_bordure((200.0, 100.0), E);
        let premier_coin = morceaux.iter().position(|m| m.tuile >= 4).unwrap();
        let dernier_bord = morceaux.iter().rposition(|m| m.tuile < 4).unwrap();
        assert!(dernier_bord < premier_coin);
    }

    /// Les bords haut et bas sont ranges sur le flanc dans le fichier : poses
    /// a plat, ils mettent une rangee de traits verticaux en haut et en bas de
    /// chaque infobulle.
    #[test]
    fn seuls_les_bords_horizontaux_tournent_dun_quart_de_tour() {
        let morceaux = morceaux_de_bordure((200.0, 100.0), E);
        for m in &morceaux {
            let attendu = m.tuile == 2 || m.tuile == 3;
            assert_eq!(m.quart_de_tour, attendu, "tuile {}", m.tuile);
        }
    }

    /// Les bords sont carreles a la taille de la tuile, pas etires : c'est la
    /// difference entre une bordure et un degrade.
    #[test]
    fn un_bord_se_carrelle_a_la_taille_de_la_tuile() {
        // 100 de haut, moins les deux coins de 16 : 68 a couvrir, soit quatre
        // tuiles de 16 et une de 4.
        let morceaux = morceaux_de_bordure((200.0, 100.0), E);
        let gauche = tuiles(&morceaux, 0);
        assert_eq!(gauche.len(), 5);
        let total: f32 = gauche.iter().map(|m| m.taille.1).sum();
        assert!((total - 68.0).abs() < 0.01, "couverture {total}");
        assert!((gauche[0].taille.1 - E).abs() < 0.01);
        // La derniere est coupee court plutot que de deborder.
        assert!((gauche[4].taille.1 - 4.0).abs() < 0.01);
    }

    /// Une bordure se carrelle tous les seize pixels : un cadre large comme
    /// l'ecran en demanderait des centaines pour ne rien dire de plus.
    #[test]
    fn le_nombre_de_tuiles_est_plafonne() {
        let morceaux = morceaux_de_bordure((4000.0, 100.0), E);
        let haut = tuiles(&morceaux, 2);
        assert!(haut.len() <= 64, "{} tuiles", haut.len());
        let total: f32 = haut.iter().map(|m| m.taille.0).sum();
        assert!((total - (4000.0 - 2.0 * E)).abs() < 0.01, "couverture {total}");
    }

    /// Un cadre plus petit que deux fois sa bordure : les cotes se
    /// chevaucheraient et le centre passerait en negatif.
    #[test]
    fn un_cadre_plus_petit_que_sa_bordure_ne_produit_pas_de_taille_negative() {
        let morceaux = morceaux_de_bordure((10.0, 10.0), E);
        for m in &morceaux {
            assert!(m.taille.0 > 0.0 && m.taille.1 > 0.0, "{m:?}");
        }
    }

    #[test]
    fn un_cadre_vide_ou_sans_bordure_ne_produit_rien() {
        assert!(morceaux_de_bordure((200.0, 100.0), 0.0).is_empty());
        assert!(morceaux_de_bordure((0.0, 100.0), E).is_empty());
    }

    /// Le fond rentre de ses marges, sinon il transparait sous la bordure
    /// dessinee par-dessus.
    #[test]
    fn le_fond_rentre_de_ses_marges() {
        let (centre, taille) = rectangle_du_fond((200.0, 100.0), (5.0, 5.0, 5.0, 5.0)).unwrap();
        assert_eq!(taille, (190.0, 90.0));
        assert_eq!(centre, (0.0, 0.0));
    }

    /// Des marges asymetriques decalent le centre : les prendre pour
    /// symetriques fait glisser le fond sous un bord.
    #[test]
    fn des_marges_asymetriques_decalent_le_centre() {
        let (centre, taille) = rectangle_du_fond((200.0, 100.0), (10.0, 0.0, 0.0, 4.0)).unwrap();
        assert_eq!(taille, (190.0, 96.0));
        assert_eq!(centre, (5.0, 2.0));
    }

    #[test]
    fn des_marges_qui_referment_le_cadre_ne_rendent_rien() {
        assert!(rectangle_du_fond((10.0, 10.0), (6.0, 6.0, 0.0, 0.0)).is_none());
    }
}

#[cfg(test)]
mod tsk675_liens {
    use super::strip_wow_escape_codes;

    #[test]
    fn le_n_echappe_est_un_saut_de_ligne() {
        assert_eq!(strip_wow_escape_codes("Loup Niveau 1 |nBete"), "Loup Niveau 1 \nBete");
    }

    #[test]
    fn un_lien_garde_son_texte_et_la_suite() {
        let brut = "|Hunit:0x12:Moi|hMoi|h gains |cffffffff8|r Health from |Hspell:774|h|cffffffffRejuvenation|r|h.";
        assert_eq!(strip_wow_escape_codes(brut), "Moi gains 8 Health from Rejuvenation.");
    }
}
