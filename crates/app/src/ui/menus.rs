//! Menús contextuales sobre filas y pestañas que se redibujan.

use gtk::prelude::*;
use gtk::{gdk, gio, glib};

/// Abre un menú contextual junto a `near`.
///
/// El menú no se cuelga de `near`, sino del contenedor más alto de la
/// ventana que lo contiene. Las filas y las pestañas se destruyen y se
/// vuelven a crear en cada redibujo, a veces con el menú abierto, y un menú
/// colgado de un widget que desaparece tumba la aplicación.
pub fn popup(near: &impl IsA<gtk::Widget>, menu: &gio::Menu) {
    let near = near.as_ref();
    let Some(anchor) = anchor_of(near) else { return };
    let area = near.compute_bounds(&anchor).map(|bounds| {
        gdk::Rectangle::new(
            bounds.x() as i32,
            bounds.y() as i32,
            bounds.width().max(1.0) as i32,
            bounds.height().max(1.0) as i32,
        )
    });
    show(&anchor, area, menu);
}

/// Abre un menú contextual en un punto de `near`, para los clics que no caen
/// sobre ninguna fila.
pub fn popup_at(near: &impl IsA<gtk::Widget>, x: f64, y: f64, menu: &gio::Menu) {
    let near = near.as_ref();
    let Some(anchor) = anchor_of(near) else { return };
    let area = near
        .compute_point(&anchor, &gtk::graphene::Point::new(x as f32, y as f32))
        .map(|point| gdk::Rectangle::new(point.x() as i32, point.y() as i32, 1, 1));
    show(&anchor, area, menu);
}

/// El contenedor más alto de la ventana que contiene a `near`.
fn anchor_of(near: &gtk::Widget) -> Option<gtk::Widget> {
    let mut anchor: Option<gtk::Widget> = None;
    let mut current = near.parent();
    while let Some(widget) = current {
        if widget.is::<gtk::Box>() {
            anchor = Some(widget.clone());
        }
        current = widget.parent();
    }
    anchor
}

fn show(anchor: &gtk::Widget, area: Option<gdk::Rectangle>, menu: &gio::Menu) {
    let popover = gtk::PopoverMenu::from_model(Some(menu));
    popover.set_parent(anchor);
    popover.set_has_arrow(false);
    popover.set_position(gtk::PositionType::Bottom);
    if area.is_some() {
        popover.set_pointing_to(area.as_ref());
    }
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

/// Entrada de menú que lanza una acción con un texto como destino.
pub fn item(label: &str, action: &str, target: &str) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(label), None);
    item.set_action_and_target_value(Some(action), Some(&target.to_variant()));
    item
}
