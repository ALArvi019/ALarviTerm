//! Barra lateral: grupos plegables con sus sesiones y el estado de cada una.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use alarviterm_core::model::Project;
use alarviterm_core::plugins::{self, Tone};
use alarviterm_core::search::{SessionFilter, StatusFilter};
use alarviterm_core::sessions::{SessionView, Snapshot};

use super::status;

/// A qué se refiere una fila de la lista.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowTarget {
    Session(String),
    Group(i64),
    Ungrouped,
}

const UNGROUPED_NAME: &str = "u";

pub fn row_target(row: &gtk::ListBoxRow) -> Option<RowTarget> {
    let name = row.widget_name();
    if name == UNGROUPED_NAME {
        Some(RowTarget::Ungrouped)
    } else if let Some(id) = name.strip_prefix("s:") {
        Some(RowTarget::Session(id.to_string()))
    } else if let Some(id) = name.strip_prefix("g:") {
        id.parse().ok().map(RowTarget::Group)
    } else {
        None
    }
}

struct SessionRow {
    row: gtk::ListBoxRow,
    dot: gtk::Box,
    detail: gtk::Label,
    /// Lo que añaden los complementos: etiqueta, cronómetro y botones.
    extras: gtk::Box,
}

/// A partir de aquí un menú contextual se nota lento.
const SLOW_MENU: std::time::Duration = std::time::Duration::from_millis(150);

/// Lo que un complemento pone en la fila de una sesión.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RowExtra {
    /// Posición del complemento entre los cargados: fija el orden de sus columnas.
    pub plugin: usize,
    pub badge: Option<String>,
    pub tone: Tone,
    pub timer_since: Option<i64>,
    pub tooltip: Option<String>,
    pub buttons: Vec<RowButton>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowButton {
    pub label: String,
    /// Texto corto que se enseña en lugar del icono.
    pub text: Option<String>,
    pub icon: Option<String>,
    /// Imagen propia del complemento, que manda sobre el icono del tema.
    pub icon_file: Option<std::path::PathBuf>,
    pub tone: Tone,
    /// Columna del botón dentro de las de su complemento.
    pub slot: String,
    /// Parámetro de la acción `win.plugin-action`.
    pub target: String,
}

pub struct Sidebar {
    pub root: gtk::Box,
    pub list: gtk::ListBox,
    menu: gtk::PopoverMenu,
    rows: RefCell<HashMap<String, SessionRow>>,
    /// Puesto que los complementos dan a cada sesión dentro de su grupo.
    ranks: RefCell<HashMap<String, i64>>,
    /// Señal de estado de cada grupo plegado, por su identificador.
    summaries: RefCell<HashMap<i64, GroupSummary>>,
    /// Sesiones visibles, en el orden en que aparecen.
    order: RefCell<Vec<String>>,
    search_bar: gtk::Revealer,
    search: gtk::SearchEntry,
    status: gtk::DropDown,
    search_toggle: gtk::ToggleButton,
    /// Enlace discreto a las sesiones archivadas, con cuántas hay.
    archived: gtk::Button,
    /// Texto de la lista vacía, que cita el atajo vigente.
    empty_hint: RefCell<String>,
    /// Cronómetros de los complementos a la vista, con su instante de inicio.
    timers: RefCell<Vec<(gtk::Label, i64)>>,
    /// Lo último que se pintó de los complementos, para no rehacer las filas
    /// cuando un refresco no trae nada nuevo. Vacío tras `rebuild`.
    shown: RefCell<Option<HashMap<String, Vec<RowExtra>>>>,
    /// Sesiones marcadas para actuar sobre todas a la vez.
    marked: RefCell<Vec<String>>,
    /// Sesión desde la que Mayús extiende la marca.
    anchor: RefCell<Option<String>>,
}

/// Qué hace la ventana con lo que ocurre en el buscador.
pub struct SearchCallbacks {
    /// Cambió el texto o el filtro de estado.
    pub changed: Rc<dyn Fn()>,
    /// Intro: abrir la primera sesión que coincide.
    pub accepted: Rc<dyn Fn()>,
    /// Se cerró el buscador.
    pub closed: Rc<dyn Fn()>,
}

impl Sidebar {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("mt-sidebar");

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        header.set_margin_top(4);
        header.set_margin_bottom(2);
        header.set_margin_start(14);
        header.set_margin_end(6);
        // El nombre de la sección lo da ya la pestaña de arriba: aquí solo
        // hace falta el hueco que empuja los botones a la derecha.
        let title = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        title.set_hexpand(true);
        let add_group = gtk::Button::from_icon_name("folder-new-symbolic");
        add_group.add_css_class("flat");
        add_group.set_tooltip_text(Some("Nuevo grupo"));
        add_group.set_action_name(Some("win.new-group"));
        let search_toggle = gtk::ToggleButton::new();
        search_toggle.set_icon_name("system-search-symbolic");
        search_toggle.add_css_class("flat");
        header.append(&title);
        header.append(&search_toggle);
        header.append(&add_group);

        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Nombre, carpeta o grupo"));
        search.set_search_delay(60);
        search.set_hexpand(true);
        let labels: Vec<&str> = StatusFilter::ALL.iter().map(|f| f.label()).collect();
        let status = gtk::DropDown::from_strings(&labels);
        status.set_tooltip_text(Some("Filtrar por estado"));
        status.add_css_class("mt-filter");
        let search_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        search_box.set_margin_top(4);
        search_box.set_margin_bottom(4);
        search_box.set_margin_start(10);
        search_box.set_margin_end(8);
        search_box.append(&search);
        search_box.append(&status);
        let search_bar = gtk::Revealer::new();
        search_bar.set_transition_duration(110);
        search_bar.set_child(Some(&search_box));

        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.set_activate_on_single_click(true);
        list.set_margin_bottom(8);

        let scroller = gtk::ScrolledWindow::new();
        scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroller.set_vexpand(true);
        scroller.set_child(Some(&list));

        root.append(&header);
        root.append(&search_bar);
        root.append(&scroller);
        let archived = gtk::Button::new();
        archived.add_css_class("flat");
        archived.add_css_class("mt-archived-link");
        archived.set_halign(gtk::Align::Start);
        archived.set_margin_start(8);
        archived.set_margin_bottom(4);
        archived.set_action_name(Some("win.archived-sessions"));
        archived.set_tooltip_text(Some("Sesiones archivadas: verlas y recuperarlas"));
        archived.set_visible(false);
        root.append(&archived);

        let menu = gtk::PopoverMenu::from_model(gio::MenuModel::NONE);
        // Cuelga del contenedor y no de la lista: vaciar una lista con un
        // popover como hijo no termina nunca.
        menu.set_parent(&root);
        menu.set_has_arrow(false);
        menu.set_halign(gtk::Align::Start);
        let menu_weak = menu.downgrade();
        root.connect_destroy(move |_| {
            if let Some(menu) = menu_weak.upgrade() {
                menu.unparent();
            }
        });

        Self {
            root,
            list,
            menu,
            rows: RefCell::new(HashMap::new()),
            ranks: RefCell::new(HashMap::new()),
            summaries: RefCell::new(HashMap::new()),
            order: RefCell::new(Vec::new()),
            search_bar,
            search,
            status,
            search_toggle,
            archived,
            empty_hint: RefCell::new(String::new()),
            timers: RefCell::new(Vec::new()),
            shown: RefCell::new(None),
            marked: RefCell::new(Vec::new()),
            anchor: RefCell::new(None),
        }
    }

    pub fn connect_search(&self, callbacks: SearchCallbacks) {
        let changed = callbacks.changed.clone();
        self.search.connect_search_changed(move |_| changed());
        let changed = callbacks.changed.clone();
        self.status.connect_selected_notify(move |_| changed());
        let accepted = callbacks.accepted.clone();
        self.search.connect_activate(move |_| accepted());

        let toggle = self.search_toggle.downgrade();
        self.search.connect_stop_search(move |_| {
            if let Some(toggle) = toggle.upgrade() {
                toggle.set_active(false);
            }
        });
        // Con el desplegable enfocado, Esc también cierra el buscador.
        let keys = gtk::EventControllerKey::new();
        let toggle = self.search_toggle.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| match (key, toggle.upgrade()) {
            (gdk::Key::Escape, Some(toggle)) => {
                toggle.set_active(false);
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        self.search_bar.add_controller(keys);

        // El botón es la única fuente de verdad de si el buscador está abierto.
        let (bar, search, status) = (self.search_bar.clone(), self.search.clone(), self.status.clone());
        let closed = callbacks.closed.clone();
        self.search_toggle.connect_toggled(move |toggle| {
            let open = toggle.is_active();
            bar.set_reveal_child(open);
            if open {
                search.grab_focus();
            } else {
                // Cerrar el buscador quita el filtro: una lista filtrada sin
                // nada a la vista que lo diga confunde.
                search.set_text("");
                status.set_selected(0);
                closed();
            }
        });
    }

    pub fn set_hints(&self, search_shortcut: Option<&str>, new_session_shortcut: Option<&str>) {
        let tooltip = match search_shortcut {
            Some(keys) => format!("Buscar y filtrar sesiones ({keys})"),
            None => "Buscar y filtrar sesiones".to_string(),
        };
        self.search_toggle.set_tooltip_text(Some(&tooltip));
        *self.empty_hint.borrow_mut() = match new_session_shortcut {
            Some(keys) => format!("Aún no hay sesiones.\n{keys} crea la primera."),
            None => "Aún no hay sesiones.".to_string(),
        };
    }

    /// Abre el buscador y le da el foco. Si ya lo tiene, lo cierra.
    pub fn toggle_search(&self) {
        let focused = self.search.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN);
        if self.search_toggle.is_active() && !focused {
            self.search.grab_focus();
            // Lo escrito antes queda seleccionado, para sustituirlo al teclear.
            self.search.select_region(0, -1);
        } else {
            self.search_toggle.set_active(!self.search_toggle.is_active());
        }
    }

    /// Muestra el buscador con un filtro de estado ya elegido.
    pub fn set_status_filter(&self, filter: StatusFilter) {
        self.search_toggle.set_active(true);
        let index = StatusFilter::ALL.iter().position(|f| *f == filter).unwrap_or(0);
        self.status.set_selected(index as u32);
    }

    pub fn filter(&self) -> SessionFilter {
        if !self.search_toggle.is_active() {
            return SessionFilter::default();
        }
        SessionFilter {
            query: self.search.text().to_string(),
            status: StatusFilter::ALL
                .get(self.status.selected() as usize)
                .copied()
                .unwrap_or_default(),
        }
    }

    /// Texto que resume lo que la lista enseña. Si no cambia entre dos
    /// refrescos basta con actualizar los estados.
    pub fn signature(&self, snapshot: &Snapshot) -> String {
        let filter = self.filter();
        let mut signature = String::new();
        for group in &snapshot.groups {
            signature.push_str(&format!("g{}:{}:{};", group.id, group.name, group.collapsed));
        }
        for view in &snapshot.sessions {
            signature.push_str(&format!(
                "s{}:{}:{:?}:{:?}",
                view.session.id, view.session.name, view.session.group_id, view.session.project_id
            ));
            // Qué sesiones pasan el filtro depende también de su estado.
            let (group, project) = (group_name(snapshot, view), project_name(snapshot, view));
            signature.push_str(if filter.accepts(view, group, project) { ":+" } else { ":-" });
            // De ello depende el botón de arrancar o detener de su grupo.
            signature.push_str(if view.liveness.is_alive() { "a" } else { "d" });
            // Y el orden dentro del grupo, del puesto que le den los complementos.
            if let Some(rank) = self.ranks.borrow().get(&view.session.id) {
                signature.push_str(&format!("o{rank}"));
            }
            signature.push(';');
        }
        for project in &snapshot.projects {
            signature.push_str(&format!(
                "p{}:{}:{}:{}:{};",
                project.id, project.name, project.color, project.icon, project.image
            ));
        }
        if filter.is_active() {
            signature.push_str(&format!("f:{}:{}", filter.status.as_str(), filter.query));
        }
        signature
    }

    /// Reconstruye la lista entera. Solo hace falta cuando cambia la
    /// estructura (altas, bajas, renombrados, movimientos, plegados).
    pub fn rebuild(&self, snapshot: &Snapshot, selected: Option<&str>, ungrouped_collapsed: bool) {
        let archived = snapshot.sessions.iter().filter(|v| v.session.archived).count();
        self.archived.set_visible(archived > 0);
        self.archived.set_label(&match archived {
            1 => "1 archivada".to_string(),
            n => format!("{n} archivadas"),
        });
        self.list.remove_all();
        self.shown.borrow_mut().take();
        let mut rows = HashMap::new();
        let mut order = Vec::new();
        let mut summaries = HashMap::new();
        let now = alarviterm_core::now_unix();
        let filter = self.filter();
        let filtering = filter.is_active();
        // El filtro se consulta siempre: sin nada elegido oculta las archivadas.
        let accepts =
            |view: &SessionView| filter.accepts(view, group_name(snapshot, view), project_name(snapshot, view));

        // Dentro de cada grupo van primero las encendidas y debajo las
        // apagadas. Cada tanda sigue el puesto que den los complementos y,
        // a igualdad, su orden de siempre.
        let ranks = self.ranks.borrow().clone();
        let mut add_sessions = |sessions: &mut dyn Iterator<Item = &SessionView>| {
            for view in in_order(sessions, &ranks) {
                let entry = session_row(view, project_of(snapshot, view), now);
                self.list.append(&entry.row);
                order.push(view.session.id.clone());
                rows.insert(view.session.id.clone(), entry);
            }
        };

        for group in &snapshot.groups {
            let members = || {
                snapshot
                    .sessions
                    .iter()
                    .filter(|v| v.session.group_id == Some(group.id) && accepts(v))
            };
            // Al filtrar se ocultan los grupos sin coincidencias y los demás
            // se muestran abiertos, estén o no plegados.
            if filtering && members().next().is_none() {
                continue;
            }
            let collapsed = group.collapsed && !filtering;
            let (row, summary) = group_row(
                &format!("g:{}", group.id),
                &group.name,
                members().count(),
                collapsed,
                Some((group.id, members().filter(|v| v.liveness.is_alive()).count())),
            );
            self.list.append(&row);
            if collapsed {
                summaries.insert(group.id, summary);
            }
            if !collapsed {
                add_sessions(&mut members());
            }
        }

        let ungrouped_collapsed = ungrouped_collapsed && !filtering;
        let ungrouped = || {
            snapshot
                .sessions
                .iter()
                .filter(|v| v.session.group_id.is_none() && accepts(v))
        };
        if ungrouped().next().is_some() {
            // Sin grupos no hace falta cabecera: la lista es plana.
            if snapshot.groups.is_empty() {
                add_sessions(&mut ungrouped());
            } else {
                let (row, _) = group_row(
                    UNGROUPED_NAME,
                    "Sin grupo",
                    ungrouped().count(),
                    ungrouped_collapsed,
                    None,
                );
                self.list.append(&row);
                if !ungrouped_collapsed {
                    add_sessions(&mut ungrouped());
                }
            }
        }

        let nothing_matches = filtering && order.is_empty();
        if nothing_matches || (snapshot.sessions.is_empty() && snapshot.groups.is_empty()) {
            let text = if nothing_matches {
                "Ninguna sesión coincide.".to_string()
            } else {
                self.empty_hint.borrow().clone()
            };
            let hint = gtk::Label::new(Some(&text));
            hint.add_css_class("mt-empty-hint");
            hint.set_xalign(0.0);
            hint.set_margin_top(8);
            hint.set_margin_start(8);
            let row = gtk::ListBoxRow::new();
            row.set_selectable(false);
            row.set_activatable(false);
            row.set_child(Some(&hint));
            self.list.append(&row);
        }

        let selected_row = selected.and_then(|id| rows.get(id)).map(|r| r.row.clone());
        *self.rows.borrow_mut() = rows;
        *self.order.borrow_mut() = order;
        *self.summaries.borrow_mut() = summaries;
        self.update_summaries(snapshot);
        self.list.select_row(selected_row.as_ref());
        // Las filas son nuevas: la marca sigue en las sesiones que quedan a la vista.
        self.marked.borrow_mut().retain(|id| self.rows.borrow().contains_key(id));
        self.paint_marks();
    }

    /// Pone en cada grupo plegado el estado de lo que tiene dentro: así se ve
    /// sin desplegarlo si alguna de sus sesiones espera al usuario.
    fn update_summaries(&self, snapshot: &Snapshot) {
        for (group, summary) in self.summaries.borrow().iter() {
            let members = snapshot
                .sessions
                .iter()
                .filter(|v| v.session.group_id == Some(*group) && !v.session.archived);
            for class in status::STATUS_CLASSES {
                summary.dot.remove_css_class(class);
            }
            match status::summarize(members) {
                Some(info) => {
                    summary.dot.add_css_class(info.class);
                    summary.text.set_text(&info.label);
                    summary.holder.set_tooltip_text(Some(&info.tooltip));
                    summary.holder.set_visible(true);
                }
                None => summary.holder.set_visible(false),
            }
        }
    }

    /// Actualiza indicadores y textos sin tocar la estructura de la lista.
    pub fn update_status(&self, snapshot: &Snapshot) {
        let now = alarviterm_core::now_unix();
        let rows = self.rows.borrow();
        for view in &snapshot.sessions {
            if let Some(entry) = rows.get(&view.session.id) {
                apply_status(entry, view, now);
            }
        }
        self.update_summaries(snapshot);
    }

    /// Guarda el puesto que los complementos dan a cada sesión. Devuelve si
    /// ha cambiado, que es cuando hay que reconstruir la lista.
    pub fn set_ranks(&self, ranks: HashMap<String, i64>) -> bool {
        if *self.ranks.borrow() == ranks {
            return false;
        }
        *self.ranks.borrow_mut() = ranks;
        true
    }

    /// Pone en cada fila lo que los complementos dicen de su sesión. Hay que
    /// llamarlo también tras `rebuild`, que crea las filas vacías.
    pub fn set_extras(&self, extras: &HashMap<String, Vec<RowExtra>>) {
        // Casi todos los refrescos repiten lo que ya hay a la vista.
        if self.shown.borrow().as_ref() == Some(extras) {
            return;
        }
        *self.shown.borrow_mut() = Some(extras.clone());
        let now = alarviterm_core::now_unix();
        let mut timers = Vec::new();
        let rows = self.rows.borrow();
        // Solo cuentan las filas a la vista: una sesión filtrada no reserva sitio.
        let columns = extra_columns(rows.keys().filter_map(|id| extras.get(id)).flatten());
        // Cada columna mide lo mismo en todas las filas: así cada dato cae
        // siempre en el mismo sitio, y la que no lo tiene deja el hueco.
        let groups: Vec<gtk::SizeGroup> =
            columns.iter().map(|_| gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal)).collect();
        for (id, entry) in rows.iter() {
            while let Some(child) = entry.extras.first_child() {
                entry.extras.remove(&child);
            }
            let mine = extras.get(id).map(Vec::as_slice).unwrap_or_default();
            for (column, group) in columns.iter().zip(&groups) {
                let extra = mine.iter().find(|extra| extra.plugin == column.plugin);
                let cell: gtk::Widget = match (&column.kind, extra) {
                    (ColumnKind::Badge, Some(RowExtra { badge: Some(text), tone, tooltip, .. })) => {
                        let badge = gtk::Label::new(Some(text));
                        badge.add_css_class("mt-plugin-badge");
                        if let Some(class) = tone_class(*tone) {
                            badge.add_css_class(class);
                        }
                        badge.set_ellipsize(gtk::pango::EllipsizeMode::End);
                        badge.set_max_width_chars(12);
                        badge.set_tooltip_text(tooltip.as_deref());
                        badge.upcast()
                    }
                    (ColumnKind::Timer, Some(RowExtra { timer_since: Some(since), tooltip, .. })) => {
                        let timer = gtk::Label::new(Some(&plugins::timer_text(*since, now)));
                        timer.add_css_class("mt-plugin-timer");
                        timer.set_xalign(1.0);
                        timer.set_tooltip_text(tooltip.as_deref());
                        timers.push((timer.clone(), *since));
                        timer.upcast()
                    }
                    (ColumnKind::Button(slot), Some(extra)) => {
                        match extra.buttons.iter().find(|button| button.slot == *slot) {
                            Some(button) => plugin_button(button).upcast(),
                            None => gtk::Box::new(gtk::Orientation::Horizontal, 0).upcast(),
                        }
                    }
                    _ => gtk::Box::new(gtk::Orientation::Horizontal, 0).upcast(),
                };
                cell.set_valign(gtk::Align::Center);
                group.add_widget(&cell);
                entry.extras.append(&cell);
            }
            entry.extras.set_visible(!columns.is_empty());
        }
        *self.timers.borrow_mut() = timers;
    }

    /// Avanza los cronómetros. Devuelve si hay alguno a la vista.
    pub fn tick(&self) -> bool {
        let now = alarviterm_core::now_unix();
        let timers = self.timers.borrow();
        for (label, since) in timers.iter() {
            label.set_text(&plugins::timer_text(*since, now));
        }
        !timers.is_empty()
    }

    pub fn select(&self, id: Option<&str>) {
        let row = id.and_then(|id| self.rows.borrow().get(id).map(|r| r.row.clone()));
        self.list.select_row(row.as_ref());
    }

    pub fn visible_sessions(&self) -> Vec<String> {
        self.order.borrow().clone()
    }

    /// Sesiones marcadas, en el orden en que se ven.
    pub fn marked(&self) -> Vec<String> {
        let marked = self.marked.borrow();
        self.order.borrow().iter().filter(|id| marked.contains(id)).cloned().collect()
    }

    /// Sesión de la fila elegida en la lista, la que está abierta.
    fn current(&self) -> Option<String> {
        match self.list.selected_row().as_ref().and_then(row_target) {
            Some(RowTarget::Session(id)) => Some(id),
            _ => None,
        }
    }

    /// Mayús y clic: marca el tramo que va desde la última sesión tocada, o
    /// desde la abierta, hasta esta.
    pub fn mark_until(&self, id: &str) {
        let from = self.anchor.borrow().clone().or_else(|| self.current());
        let from = from.unwrap_or_else(|| id.to_string());
        *self.marked.borrow_mut() = span(&self.order.borrow(), &from, id);
        *self.anchor.borrow_mut() = Some(from);
        self.paint_marks();
    }

    /// Ctrl y clic: añade la sesión a las marcadas o la quita. La primera vez
    /// la abierta entra también, que es de la que parte el usuario.
    pub fn toggle_mark(&self, id: &str) {
        {
            let mut marked = self.marked.borrow_mut();
            if marked.is_empty() {
                marked.extend(self.current());
            }
            match marked.iter().position(|m| m == id) {
                Some(index) => {
                    marked.remove(index);
                }
                None => marked.push(id.to_string()),
            }
        }
        *self.anchor.borrow_mut() = Some(id.to_string());
        self.paint_marks();
    }

    pub fn clear_marks(&self) {
        self.anchor.borrow_mut().take();
        if self.marked.borrow().is_empty() {
            return;
        }
        self.marked.borrow_mut().clear();
        self.paint_marks();
    }

    fn paint_marks(&self) {
        let marked = self.marked.borrow();
        for (id, entry) in self.rows.borrow().iter() {
            if marked.contains(id) {
                entry.row.add_css_class("mt-marked");
            } else {
                entry.row.remove_css_class("mt-marked");
            }
        }
        // Con marcas a la vista, la fila abierta solo destaca si está entre ellas.
        if marked.is_empty() {
            self.list.remove_css_class("mt-marking");
        } else {
            self.list.add_css_class("mt-marking");
        }
    }

    /// Fila bajo la coordenada vertical dada, relativa a la lista.
    pub fn target_at(&self, y: f64) -> Option<RowTarget> {
        self.list.row_at_y(y as i32).and_then(|row| row_target(&row))
    }

    /// Abre un menú bajo lo que los complementos ponen en la fila de una
    /// sesión. Si la fila no está a la vista, arriba de la barra.
    pub fn show_menu_for(&self, session: &str, model: &gio::Menu) {
        let area = self
            .rows
            .borrow()
            .get(session)
            .and_then(|entry| entry.extras.compute_bounds(&self.root))
            .map(|bounds| {
                gtk::gdk::Rectangle::new(
                    bounds.x() as i32,
                    bounds.y() as i32,
                    bounds.width().max(1.0) as i32,
                    bounds.height().max(1.0) as i32,
                )
            })
            .unwrap_or_else(|| gtk::gdk::Rectangle::new(24, 48, 1, 1));
        self.menu.set_menu_model(Some(model));
        self.menu.set_pointing_to(Some(&area));
        self.menu.popup();
    }

    /// Abre el menú contextual en un punto dado en coordenadas de la lista.
    /// `started` es el momento del clic que lo pidió.
    pub fn show_menu(&self, model: &gio::Menu, x: f64, y: f64, started: std::time::Instant) {
        let (x, y) = self
            .list
            .compute_point(&self.root, &gtk::graphene::Point::new(x as f32, y as f32))
            .map(|p| (f64::from(p.x()), f64::from(p.y())))
            .unwrap_or((x, y));
        self.menu.set_menu_model(Some(model));
        self.menu
            .set_pointing_to(Some(&gtk::gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        let built = started.elapsed();
        self.menu.popup();
        // Un menú que tarda en verse se anota, con el reparto del tiempo:
        // montarlo, pedir que se abra y que llegue a pintarse.
        let asked = started.elapsed();
        self.menu.add_tick_callback(move |menu, _| {
            if !menu.is_mapped() {
                return glib::ControlFlow::Continue;
            }
            let shown = started.elapsed();
            if shown > SLOW_MENU {
                log::warn!(
                    "menú contextual lento: {} ms en montarlo, {} ms en abrirlo, {} ms hasta pintarse",
                    built.as_millis(),
                    (asked - built).as_millis(),
                    (shown - asked).as_millis()
                );
            }
            glib::ControlFlow::Break
        });
    }
}

/// `power` es el identificador del grupo y cuántas de sus sesiones a la vista
/// están en marcha. Con él la cabecera lleva un botón que las arranca todas
/// si están paradas, o las detiene si hay alguna en marcha.
fn group_row(
    widget_name: &str,
    name: &str,
    count: usize,
    collapsed: bool,
    power: Option<(i64, usize)>,
) -> (gtk::ListBoxRow, GroupSummary) {
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let arrow = gtk::Image::from_icon_name(if collapsed { "pan-end-symbolic" } else { "pan-down-symbolic" });
    arrow.set_pixel_size(16);
    arrow.add_css_class("mt-arrow");
    let label = gtk::Label::new(Some(&name.to_uppercase()));
    label.add_css_class("mt-group-name");
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let counter = gtk::Label::new(Some(&count.to_string()));
    counter.add_css_class("mt-group-count");
    // Estado resumido de sus sesiones. Solo se enseña con el grupo plegado.
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("mt-dot");
    dot.set_valign(gtk::Align::Center);
    let text = gtk::Label::new(None);
    text.add_css_class("mt-group-state");
    let holder = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    holder.append(&dot);
    holder.append(&text);
    holder.set_visible(false);
    content.append(&arrow);
    content.append(&label);
    content.append(&holder);
    if let Some((group, alive)) = power.filter(|_| count > 0) {
        // Un interruptor: encendido con sesiones en marcha, apagado sin ellas.
        let (tooltip, action) = if alive == 0 {
            ("Grupo apagado. Pulsa para encender sus sesiones, cada una con su conversación", "win.group-start")
        } else {
            ("Grupo encendido. Pulsa para apagar sus sesiones. Siguen en la lista para encenderlas después", "win.group-stop")
        };
        if alive > 0 && alive < count {
            counter.set_text(&format!("{alive}/{count}"));
        }
        let button = gtk::Button::from_icon_name("system-shutdown-symbolic");
        button.add_css_class("flat");
        button.add_css_class("mt-group-power");
        if alive > 0 {
            button.add_css_class("on");
        }
        button.set_valign(gtk::Align::Center);
        button.set_tooltip_text(Some(tooltip));
        // Como los botones de los complementos: la lista se rehace a menudo
        // y no conviene atar cada botón a su acción.
        let target = group.to_string().to_variant();
        button.connect_clicked(move |button| {
            let _ = button.activate_action(action, Some(&target));
        });
        content.append(&button);
    }
    content.append(&counter);

    let row = gtk::ListBoxRow::new();
    row.set_widget_name(widget_name);
    row.add_css_class("mt-group");
    row.set_selectable(false);
    row.set_child(Some(&content));
    (row, GroupSummary { holder, dot, text })
}

/// Señal de estado de un grupo plegado.
struct GroupSummary {
    holder: gtk::Box,
    dot: gtk::Box,
    text: gtk::Label,
}

fn session_row(view: &SessionView, project: Option<&Project>, now: i64) -> SessionRow {
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("mt-dot");
    dot.set_valign(gtk::Align::Center);

    let name = gtk::Label::new(Some(&view.session.name));
    name.add_css_class("mt-session-name");
    name.set_xalign(0.0);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);

    let detail = gtk::Label::new(None);
    detail.add_css_class("mt-session-detail");
    detail.set_xalign(0.0);
    detail.set_ellipsize(gtk::pango::EllipsizeMode::End);

    name.set_hexpand(true);
    let title = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    title.append(&name);
    if let Some(project) = project {
        title.append(&super::projects::chip(project));
    }

    // Lo que ponen los complementos va en la segunda línea, a la derecha del
    // estado: así el nombre dispone de todo el ancho de la fila.
    let extras = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    extras.set_valign(gtk::Align::Center);
    extras.set_visible(false);
    detail.set_hexpand(true);
    let second = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    second.append(&detail);
    second.append(&extras);

    let texts = gtk::Box::new(gtk::Orientation::Vertical, 1);
    texts.set_hexpand(true);
    texts.append(&title);
    texts.append(&second);

    let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    content.append(&dot);
    content.append(&texts);

    let row = gtk::ListBoxRow::new();
    row.set_widget_name(&format!("s:{}", view.session.id));
    row.add_css_class("mt-session");
    if view.session.archived {
        row.add_css_class("mt-archived");
    }
    row.set_child(Some(&content));

    super::dnd::make_draggable(&row, &view.session.id);

    let entry = SessionRow { row, dot, detail, extras };
    apply_status(&entry, view, now);
    entry
}

fn apply_status(entry: &SessionRow, view: &SessionView, now: i64) {
    let info = status::describe(view);
    for class in status::STATUS_CLASSES {
        entry.dot.remove_css_class(class);
    }
    entry.dot.add_css_class(info.class);

    let mut detail = info.label.clone();
    if let Some(agent) = &view.agent {
        // Con eventos de Claude Code interesa desde cuándo está así.
        if now - agent.since >= 60 {
            detail.push_str(", ");
            detail.push_str(&status::relative_time(now, agent.since));
        }
    } else if view.liveness.is_alive() {
        if let Some(at) = view.last_output_at {
            detail.push_str(", salida ");
            detail.push_str(&status::relative_time(now, at));
        }
    }
    entry.detail.set_text(&detail);

    entry.dot.set_tooltip_text(Some(&info.tooltip));
}

/// Qué lleva una columna de datos de complemento.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ColumnKind {
    /// Botón de las acciones que comparten este nombre de columna.
    Button(String),
    Timer,
    Badge,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExtraColumn {
    plugin: usize,
    kind: ColumnKind,
}

/// Las sesiones encendidas delante y las apagadas detrás. Dentro de cada
/// tanda, por el puesto que les den los complementos, con las que no tienen
/// ninguno al final, y a igualdad en el orden en que venían.
fn in_order<'a>(
    sessions: &mut dyn Iterator<Item = &'a SessionView>,
    ranks: &HashMap<String, i64>,
) -> Vec<&'a SessionView> {
    let mut sorted: Vec<&SessionView> = sessions.collect();
    sorted.sort_by_key(|view| (!view.liveness.is_alive(), ranks.get(&view.session.id).copied().unwrap_or(i64::MAX)));
    sorted
}

/// Columnas que hacen falta para enseñar lo que los complementos dicen de
/// todas las sesiones: por complemento, sus botones, su cronómetro y su
/// etiqueta. Un botón va tanto más a la derecha cuanto más tarde llega a
/// aparecer en alguna fila, así el que no siempre está no descoloca al resto.
fn extra_columns<'a>(extras: impl Iterator<Item = &'a RowExtra>) -> Vec<ExtraColumn> {
    #[derive(Default)]
    struct Seen {
        slots: Vec<(String, usize)>,
        timer: bool,
        badge: bool,
    }
    let mut seen: std::collections::BTreeMap<usize, Seen> = std::collections::BTreeMap::new();
    for extra in extras {
        let plugin = seen.entry(extra.plugin).or_default();
        plugin.timer |= extra.timer_since.is_some();
        plugin.badge |= extra.badge.is_some();
        for (position, button) in extra.buttons.iter().enumerate() {
            match plugin.slots.iter_mut().find(|(slot, _)| *slot == button.slot) {
                Some((_, last)) => *last = (*last).max(position),
                None => plugin.slots.push((button.slot.clone(), position)),
            }
        }
    }
    let mut columns = Vec::new();
    for (plugin, mut found) in seen {
        found.slots.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let kinds = found
            .slots
            .into_iter()
            .map(|(slot, _)| ColumnKind::Button(slot))
            .chain(found.timer.then_some(ColumnKind::Timer))
            .chain(found.badge.then_some(ColumnKind::Badge));
        columns.extend(kinds.map(|kind| ExtraColumn { plugin, kind }));
    }
    columns
}

fn plugin_button(button: &RowButton) -> gtk::Button {
    let widget = match (&button.text, &button.icon_file, &button.icon) {
        (Some(text), _, _) => {
            let widget = gtk::Button::with_label(&text.to_uppercase());
            widget.add_css_class("mt-plugin-text");
            widget.set_halign(gtk::Align::Start);
            widget
        }
        (None, Some(file), _) => {
            let image = gtk::Image::from_file(file);
            image.set_pixel_size(14);
            let widget = gtk::Button::new();
            widget.set_child(Some(&image));
            widget
        }
        (None, None, Some(icon)) => gtk::Button::from_icon_name(icon),
        (None, None, None) => gtk::Button::with_label(&button.label),
    };
    widget.add_css_class("flat");
    widget.add_css_class("mt-plugin-button");
    if let Some(class) = tone_class(button.tone) {
        widget.add_css_class(class);
    }
    widget.set_focus_on_click(false);
    widget.set_tooltip_text(Some(&button.label));
    // La acción se lanza al pulsar en vez de atarla al botón: estos botones
    // se rehacen a menudo, y cada botón atado a una acción deja un observador
    // en la ventana que encarece montar cualquier menú.
    let target = button.target.to_variant();
    widget.connect_clicked(move |widget| {
        let _ = widget.activate_action("win.plugin-action", Some(&target));
    });
    widget
}

/// Sesiones entre dos dadas, las dos incluidas, en el orden de la lista. Si la
/// de partida ya no está a la vista, solo la de llegada.
fn span(order: &[String], from: &str, to: &str) -> Vec<String> {
    let at = |id: &str| order.iter().position(|o| o == id);
    match (at(from), at(to)) {
        (Some(a), Some(b)) => order[a.min(b)..=a.max(b)].to_vec(),
        (None, Some(b)) => vec![order[b].clone()],
        _ => Vec::new(),
    }
}

fn tone_class(tone: Tone) -> Option<&'static str> {
    match tone {
        Tone::Normal => None,
        Tone::Ok => Some("t-ok"),
        Tone::Warn => Some("t-warn"),
        Tone::Muted => Some("t-muted"),
        Tone::Danger => Some("t-danger"),
        Tone::Info => Some("t-info"),
    }
}

fn project_of<'a>(snapshot: &'a Snapshot, view: &SessionView) -> Option<&'a Project> {
    let id = view.session.project_id?;
    snapshot.projects.iter().find(|p| p.id == id)
}

fn project_name<'a>(snapshot: &'a Snapshot, view: &SessionView) -> Option<&'a str> {
    project_of(snapshot, view).map(|p| p.name.as_str())
}

fn group_name<'a>(snapshot: &'a Snapshot, view: &SessionView) -> Option<&'a str> {
    let id = view.session.group_id?;
    snapshot.groups.iter().find(|g| g.id == id).map(|g| g.name.as_str())
}

/// Entrada de menú con una acción de ventana y su parámetro de texto.
pub fn menu_item(label: &str, action: &str, target: &str) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(label), None);
    item.set_action_and_target_value(Some(action), Some(&target.to_variant()));
    item
}

pub fn plain_item(label: &str, action: &str) -> gio::MenuItem {
    gio::MenuItem::new(Some(label), Some(action))
}


#[cfg(test)]
mod tests {
    use super::*;

    fn button(slot: &str) -> RowButton {
        RowButton {
            label: slot.into(),
            text: None,
            icon: None,
            icon_file: None,
            tone: Tone::Normal,
            slot: slot.into(),
            target: String::new(),
        }
    }

    #[test]
    fn a_span_covers_both_ends_in_list_order() {
        let order: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        assert_eq!(span(&order, "b", "d"), ["b", "c", "d"]);
        assert_eq!(span(&order, "d", "b"), ["b", "c", "d"]);
        assert_eq!(span(&order, "c", "c"), ["c"]);
        assert_eq!(span(&order, "gone", "c"), ["c"]);
        assert!(span(&order, "a", "gone").is_empty());
    }

    #[test]
    fn every_row_shares_the_same_columns() {
        // Una sesión con ticket y tarea en marcha, otra sin ticket y parada,
        // y otra que solo tiene lista de tareas, de otro complemento.
        let running = RowExtra {
            plugin: 0,
            timer_since: Some(10),
            buttons: vec![button("ticket"), button("marcha")],
            ..RowExtra::default()
        };
        let stopped = RowExtra { plugin: 0, buttons: vec![button("marcha"), button("mas")], ..RowExtra::default() };
        let listed = RowExtra { plugin: 1, badge: Some("3/10".into()), ..RowExtra::default() };
        let columns = extra_columns([&listed, &stopped, &running].into_iter());
        let seen: Vec<(usize, ColumnKind)> = columns.into_iter().map(|c| (c.plugin, c.kind)).collect();
        assert_eq!(
            seen,
            vec![
                (0, ColumnKind::Button("ticket".into())),
                (0, ColumnKind::Button("marcha".into())),
                (0, ColumnKind::Button("mas".into())),
                (0, ColumnKind::Timer),
                (1, ColumnKind::Badge),
            ]
        );
        assert!(extra_columns(std::iter::empty()).is_empty());
    }
}
