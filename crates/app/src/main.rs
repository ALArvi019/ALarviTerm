mod logging;
mod ui;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use ui::window::{ExternalOpen, MainWindow};

const DEFAULT_APP_ID: &str = "io.github.alarvi019.ALarviTerm";

fn main() -> glib::ExitCode {
    logging::init();

    // Si ALarviTerm se lanza desde dentro de tmux, los clientes que se conectan a
    // nuestro servidor no deben creerse anidados en el del usuario.
    // Se hace antes de crear ningún hilo.
    std::env::remove_var("TMUX");
    std::env::remove_var("TMUX_PANE");

    // Identificador alternativo para instancias de desarrollo o de prueba que
    // no deben fundirse con la instancia de uso diario.
    let app_id = std::env::var("ALARVITERM_APP_ID").unwrap_or_else(|_| DEFAULT_APP_ID.to_string());
    let app = adw::Application::builder()
        .application_id(app_id)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    let text = glib::OptionArg::String;
    for (name, description, value) in [
        ("session", "Abre la sesión de Claude Code con ese nombre, o la crea si no existe", "NOMBRE"),
        ("cwd", "Carpeta de la sesión. Hace falta para crearla", "CARPETA"),
        ("group", "Grupo en el que se crea. Si no existe se crea también", "GRUPO"),
        ("project", "Proyecto en el que se crea", "PROYECTO"),
        ("prompt", "Texto con el que empieza la conversación si la sesión se crea", "TEXTO"),
    ] {
        app.add_main_option(name, glib::Char::from(0), glib::OptionFlags::NONE, text, description, Some(value));
    }

    // La ventana, para atender las órdenes que llegan de otras ejecuciones.
    let main_window: Rc<RefCell<Option<MainWindow>>> = Rc::default();

    // Toda ejecución pasa por aquí, también las que se lanzan con la aplicación
    // ya abierta: esas entregan sus argumentos a la primera y esperan la respuesta.
    let opened = main_window.clone();
    app.connect_command_line(move |app, command| {
        app.activate();
        let options = command.options_dict();
        let option = |name: &str| options.lookup::<String>(name).ok().flatten();
        let Some(name) = option("session") else {
            return 0.into();
        };
        // Una carpeta relativa lo es respecto a quien lanzó la orden.
        let cwd = option("cwd").map(PathBuf::from).map(|path| match command.cwd() {
            Some(base) if path.is_relative() => base.join(path),
            _ => path,
        });
        let request = ExternalOpen { name, cwd, group: option("group"), project: option("project"), prompt: option("prompt") };
        let result = match opened.borrow().as_ref() {
            Some(window) => window.open_external(request),
            None => Err("ALarviTerm no ha podido iniciarse".to_string()),
        };
        match result {
            Ok(done) => {
                log::info!("orden externa: sesión {} ({}), {}", done.id, done.name, done.action);
                command.print_literal(&format!(
                    "{{\"ok\":true,\"action\":\"{}\",\"id\":\"{}\",\"name\":{}}}\n",
                    done.action,
                    done.id,
                    json_text(&done.name)
                ));
                0.into()
            }
            Err(error) => {
                log::warn!("orden externa rechazada: {error}");
                command.print_literal(&format!("{{\"ok\":false,\"error\":{}}}\n", json_text(&error)));
                1.into()
            }
        }
    });

    let built = main_window.clone();
    app.connect_activate(move |app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        // El icono se busca por nombre en el tema. Sin instalar no existe y
        // el escritorio pone el suyo genérico.
        gtk::Window::set_default_icon_name(DEFAULT_APP_ID);
        ui::style::install();
        let crashed = logging::mark_running();
        match ui::window::MainWindow::build(app) {
            Ok(window) => {
                *built.borrow_mut() = Some(window.clone());
                window.present();
                if crashed {
                    log::warn!("la ejecución anterior no terminó con normalidad");
                    let log = logging::log_path().map(|p| alarviterm_core::paths::display_path(&p));
                    window.notice(&format!(
                        "La última vez ALarviTerm se cerró de forma inesperada. El detalle está en {}",
                        log.unwrap_or_else(|| "el registro".to_string())
                    ));
                }
            }
            Err(e) => {
                log::error!("no se pudo iniciar: {e}");
                ui::window::present_startup_error(app, &e.to_string());
            }
        }
    });

    app.connect_shutdown(|_| logging::mark_stopped());
    // Que el sistema pida terminar (cierre de sesión, kill) es un cierre normal:
    // la señal solo levanta una marca y el bucle principal sale por su pie.
    logging::watch_termination();
    {
        let app = app.clone();
        glib::timeout_add_seconds_local(1, move || {
            if logging::termination_requested() {
                app.quit();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }
    app.run()
}

/// Un texto como cadena de JSON, con sus comillas.
fn json_text(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
