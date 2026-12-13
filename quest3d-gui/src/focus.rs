//! Focus clavier des `EditBox` (TSK-442) : au plus un champ de texte actif à la
//! fois. Le focus se prend au clic gauche sur un `EditBox` (dans `gui_input_system`),
//! se perd sur `Echap` ou clic ailleurs ; la saisie physique (`KeyboardInput`) est
//! ensuite routée vers le contenu (`WidgetNode::text`) du widget focalisé.

use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::ButtonState;
use bevy::prelude::*;

use crate::render::GuiState;
use crate::widget::WidgetKind;

/// Widget `EditBox` actuellement focalisé, pour router la saisie clavier physique.
#[derive(Resource, Default)]
pub struct GuiFocusState {
    pub focused: Option<usize>,
}

/// L'hôte Lua a-t-il déjà traité la frappe de ce tour ? (TSK-671)
///
/// Deux mécaniques de saisie coexistent : celle-ci, qui écrit dans
/// `WidgetNode::text`, et celle du FrameXML, où le texte vit sur la table Lua.
/// Les laisser écrire toutes les deux donnerait deux états pour une même
/// saisie. Quand le cadre focalisé vient de l'arène Lua, l'hôte lève ce drapeau
/// et cette moitié-ci se tait : un seul domicile pour le texte.
#[derive(Resource, Default)]
pub struct ClavierInterface {
    pub consommee: bool,
}

/// TSK-1002 : touche logique d'une frappe, ramenée à une touche nommée quand elle porte un
/// caractère de contrôle. Sous Android, winit tire la touche logique de la table de caractères
/// du clavier : Retour arrière y vaut `Character("\u{8}")` et Tab `Character("\t")`, si bien que
/// le premier n'effaçait rien et le second s'insérait dans le champ.
pub fn touche_normalisee(ev: &KeyboardInput) -> Key {
    match &ev.logical_key {
        Key::Character(s) if s.chars().count() == 1 && s.chars().all(char::is_control) => match s.as_str() {
            "\u{8}" | "\u{7f}" => Key::Backspace,
            "\t" => Key::Tab,
            "\r" | "\n" => Key::Enter,
            "\u{1b}" => Key::Escape,
            _ => Key::Unidentified(bevy::input::keyboard::NativeKey::Unidentified),
        },
        autre => autre.clone(),
    }
}

/// Capture le texte tapé au clavier et l'ajoute/retire du contenu de l'`EditBox`
/// actuellement focalisé (`GuiFocusState::focused`), en respectant la disposition
/// clavier courante (`Key::Character`, valeur déjà résolue par le layout OS).
pub fn keyboard_text_input_system(
    mut events: MessageReader<KeyboardInput>,
    mut state: ResMut<GuiState>,
    mut focus: ResMut<GuiFocusState>,
    clavier: Option<Res<ClavierInterface>>,
) {
    if clavier.map(|c| c.consommee).unwrap_or(false) {
        events.clear();
        return;
    }
    let Some(idx) = focus.focused else {
        events.clear();
        return;
    };
    if state.arena.nodes.get(idx).and_then(|n| n.kind) != Some(WidgetKind::EditBox) {
        focus.focused = None;
        return;
    }

    let mut changed = false;
    for ev in events.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        match &touche_normalisee(ev) {
            Key::Escape => {
                focus.focused = None;
            }
            Key::Backspace => {
                let node = &mut state.arena.nodes[idx];
                let mut text = node.text.clone().unwrap_or_default();
                text.pop();
                node.text = Some(text);
                changed = true;
            }
            Key::Character(s) => {
                let node = &mut state.arena.nodes[idx];
                let mut text = node.text.clone().unwrap_or_default();
                text.push_str(s);
                node.text = Some(text);
                changed = true;
            }
            _ => {}
        }
    }
    if changed {
        state.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widget::{WidgetArena, WidgetKind, WidgetNode};
    use bevy::app::App;
    use bevy::input::keyboard::KeyCode;
    use bevy::MinimalPlugins;

    fn app_with_editbox() -> (App, usize) {
        let mut arena = WidgetArena::default();
        let idx = arena.push(WidgetNode::new("Account", Some(WidgetKind::EditBox)));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_message::<KeyboardInput>();
        app.insert_resource(GuiState { arena, ..Default::default() });
        app.insert_resource(GuiFocusState { focused: Some(idx) });
        app.add_systems(Update, keyboard_text_input_system);
        (app, idx)
    }

    fn send_char(app: &mut App, c: char) {
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::KeyA,
            logical_key: Key::Character(c.to_string().into()),
            state: ButtonState::Pressed,
            text: Some(c.to_string().into()),
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    }

    #[test]
    fn typed_characters_are_appended_to_focused_editbox() {
        let (mut app, idx) = app_with_editbox();
        send_char(&mut app, 'a');
        send_char(&mut app, 'b');
        app.update();
        let state = app.world().resource::<GuiState>();
        assert_eq!(state.arena.nodes[idx].text.as_deref(), Some("ab"));
    }

    #[test]
    fn backspace_removes_last_character() {
        let (mut app, idx) = app_with_editbox();
        send_char(&mut app, 'a');
        send_char(&mut app, 'b');
        app.update();
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Backspace,
            logical_key: Key::Backspace,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        let state = app.world().resource::<GuiState>();
        assert_eq!(state.arena.nodes[idx].text.as_deref(), Some("a"));
    }

    /// TSK-1002 : Retour arriere et Tab tels que winit les livre sous Android.
    #[test]
    fn les_caracteres_de_controle_ne_s_inserent_pas() {
        let (mut app, idx) = app_with_editbox();
        send_char(&mut app, 'a');
        send_char(&mut app, 'b');
        send_char(&mut app, '\t');
        send_char(&mut app, '\u{8}');
        app.update();
        let text = app.world().resource::<GuiState>().arena.nodes[idx].text.clone();
        assert_eq!(text.as_deref(), Some("a"));
    }

    #[test]
    fn escape_clears_focus() {
        let (mut app, _idx) = app_with_editbox();
        app.world_mut().write_message(KeyboardInput {
            key_code: KeyCode::Escape,
            logical_key: Key::Escape,
            state: ButtonState::Pressed,
            text: None,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        assert_eq!(app.world().resource::<GuiFocusState>().focused, None);
    }
}
