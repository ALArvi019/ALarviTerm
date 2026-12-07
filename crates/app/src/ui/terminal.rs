//! Terminal real: un widget VTE cuyo PTY ejecuta el comando de conexión que
//! entrega el backend. No hay emulación propia.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use alarviterm_core::sessions::AttachCommand;
use alarviterm_core::settings::{Cursor, Profile};
use vte::prelude::*;

use super::style;

/// Aplica a un terminal el aspecto de un perfil. Vale tanto al crearlo como
/// al cambiar los ajustes con el terminal ya abierto.
pub fn apply_profile(terminal: &vte::Terminal, profile: &Profile) {
    let colors = style::terminal_colors(&profile.scheme);
    let palette: Vec<&gdk::RGBA> = colors.palette.iter().collect();
    terminal.set_colors(Some(&colors.foreground), Some(&colors.background), &palette);
    for class in style::SCHEME_CLASSES {
        terminal.remove_css_class(class);
    }
    terminal.add_css_class(colors.class);
    terminal.set_font(Some(&gtk::pango::FontDescription::from_string(&profile.font)));
    terminal.set_cursor_shape(match profile.cursor {
        Cursor::Block => vte::CursorShape::Block,
        Cursor::Bar => vte::CursorShape::Ibeam,
        Cursor::Underline => vte::CursorShape::Underline,
    });
    terminal.set_cursor_blink_mode(if profile.blink {
        vte::CursorBlinkMode::On
    } else {
        vte::CursorBlinkMode::Off
    });
}

/// Crea el terminal y lanza en él el comando de conexión. `on_exit` se llama
/// cuando ese comando termina (sesión cerrada o cliente desconectado).
pub fn spawn(
    attach: &AttachCommand,
    cwd: &Path,
    profile: &Profile,
    on_exit: impl Fn(&vte::Terminal) + 'static,
) -> vte::Terminal {
    let terminal = vte::Terminal::new();
    terminal.add_css_class("mt-terminal");
    terminal.set_hexpand(true);
    terminal.set_vexpand(true);

    apply_profile(&terminal, profile);
    // El historial lo guarda el backend. El del widget sería una copia.
    terminal.set_scrollback_lines(0);
    terminal.set_mouse_autohide(true);
    terminal.set_audible_bell(false);
    terminal.set_allow_hyperlink(true);

    install_keys(&terminal);
    install_links(&terminal);
    terminal.connect_child_exited(move |terminal, _status| on_exit(terminal));

    let argv: Vec<&str> = attach.argv.iter().map(String::as_str).collect();
    let env: Vec<String> = attach.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let env: Vec<&str> = env.iter().map(String::as_str).collect();
    let cwd = cwd.to_string_lossy();
    terminal.spawn_async(
        vte::PtyFlags::DEFAULT,
        Some(cwd.as_ref()),
        &argv,
        &env,
        glib::SpawnFlags::DEFAULT,
        || {},
        -1,
        gio::Cancellable::NONE,
        |result| {
            if let Err(e) = result {
                log::error!("no se pudo lanzar el comando de conexión: {e}");
            }
        },
    );
    terminal
}

/// Direcciones que se reconocen en el texto del terminal. No acaban en un
/// signo de puntuación, que casi siempre es de la frase y no del enlace.
const LINK_PATTERN: &str = r"(?:https?://|mailto:)[\w\-.~:/?#\[\]@!$&'()*+,;=%]*[\w\-~/#@$&*+=%]";

/// Solo se abren direcciones de la red y de correo, vengan del texto o de un
/// enlace que el programa haya marcado como tal.
fn openable(link: &str) -> bool {
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| link.len() > scheme.len() && link[..scheme.len()].eq_ignore_ascii_case(scheme))
}

fn link_at(terminal: &vte::Terminal, x: f64, y: f64) -> Option<String> {
    terminal
        .check_hyperlink_at(x, y)
        .or_else(|| terminal.check_match_at(x, y).0)
        .map(String::from)
        .filter(|link| openable(link))
}

/// Los enlaces se comportan como en una página: mano al pasar por encima y
/// un clic los abre. Con Mayús el clic sigue siendo del programa, para poder
/// seleccionar texto que empieza en un enlace.
fn install_links(terminal: &vte::Terminal) {
    // De PCRE2: varias líneas, texto en UTF-8 y clases de caracteres Unicode.
    const FLAGS: u32 = 0x0000_0400 | 0x0008_0000 | 0x0002_0000;
    match vte::Regex::for_match(LINK_PATTERN, FLAGS) {
        Ok(regex) => {
            let tag = terminal.match_add_regex(&regex, 0);
            terminal.match_set_cursor_name(tag, "pointer");
        }
        Err(e) => log::warn!("no se pudo preparar la detección de enlaces: {e}"),
    }

    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let pressed: Rc<RefCell<Option<String>>> = Rc::default();
    let weak = terminal.downgrade();
    let held = pressed.clone();
    click.connect_pressed(move |gesture, presses, x, y| {
        let shift = gesture.current_event_state().contains(gdk::ModifierType::SHIFT_MASK);
        let link = weak
            .upgrade()
            .filter(|_| presses == 1 && !shift)
            .and_then(|terminal| link_at(&terminal, x, y));
        if link.is_some() {
            // El clic es del enlace: no llega al programa del terminal.
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
        *held.borrow_mut() = link;
    });
    let weak = terminal.downgrade();
    click.connect_released(move |_, _, x, y| {
        let Some(link) = pressed.borrow_mut().take() else { return };
        let Some(terminal) = weak.upgrade() else { return };
        // Soltar fuera del enlace lo cancela, como en un botón.
        if link_at(&terminal, x, y).as_deref() != Some(link.as_str()) {
            return;
        }
        let window = terminal.root().and_downcast::<gtk::Window>();
        gtk::UriLauncher::new(&link).launch(window.as_ref(), gio::Cancellable::NONE, |result| {
            if let Err(e) = result {
                log::warn!("no se pudo abrir el enlace: {e}");
            }
        });
    });
    terminal.add_controller(click);
}

fn install_keys(terminal: &vte::Terminal) {
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = terminal.downgrade();
    keys.connect_key_pressed(move |_, key, _code, state| {
        let Some(terminal) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        let alt = state.contains(gdk::ModifierType::ALT_MASK);
        match key {
            gdk::Key::C | gdk::Key::c if ctrl && shift => {
                terminal.copy_clipboard_format(vte::Format::Text);
                glib::Propagation::Stop
            }
            gdk::Key::V | gdk::Key::v if ctrl && shift => {
                terminal.paste_clipboard();
                glib::Propagation::Stop
            }
            // VTE envía lo mismo para Intro y Mayús+Intro. Claude Code entiende
            // ESC seguido de retorno como salto de línea sin enviar.
            gdk::Key::Return | gdk::Key::KP_Enter if shift && !ctrl && !alt => {
                terminal.feed_child(b"\x1b\r");
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    });
    terminal.add_controller(keys);
}
