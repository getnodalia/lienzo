//! The Linux desktop's global menu: Lienzo's menus exported over D-Bus by `nodalia-global-menu`, so
//! a top bar that shows the focused app's menus (Nodalix's) shows Lienzo's. The menus are the
//! in-window bar's (`native_menu::plain_layout`); this file only hands them to the shared crate and
//! the chosen commands back. Without such a top bar the window keeps drawing its menus
//! ([`native_menu::Backend::shown`]).

use lienzo_ui_egui::native_menu::{self, Backend, Event, MenuBar, Node};
use nodalia_global_menu::{Action, Entry, GlobalMenu, Menu};

pub struct LinuxMenu {
    menu: GlobalMenu,
}

impl Backend for LinuxMenu {
    fn sync(&mut self, bar: &MenuBar) {
        self.menu.update(&menus(bar));
    }

    fn drain(&mut self) -> Vec<Event> {
        self.menu.take().into_iter().map(Event::Click).collect()
    }

    fn shown(&self) -> bool {
        self.menu.shown()
    }
}

/// The bar as the shared crate describes menus.
fn menus(bar: &MenuBar) -> Vec<Menu> {
    bar.menus.iter().map(|m| Menu::new(m.title.clone(), entries(&m.children))).collect()
}

fn entries(nodes: &[Node]) -> Vec<Entry> {
    nodes
        .iter()
        .filter_map(|n| match n {
            Node::Item(it) => {
                let mut action = Action::new(it.id.clone(), it.label.clone()).enabled(it.enabled);
                if let Some(on) = it.checked {
                    action = action.checked(on);
                }
                Some(Entry::Action(action))
            }
            Node::Separator => Some(Entry::Separator),
            Node::Submenu { label, children, .. } => Some(Entry::Submenu(Menu::new(label.clone(), entries(children)))),
            // AppKit's own items: not on Linux.
            Node::Standard(_) => None,
        })
        .collect()
}

/// Export the menus now. `None` without a session bus: the window then draws its menus.
pub fn install(ctx: &egui::Context, app: &lienzo_ui_egui::LienzoApp) -> Option<native_menu::NativeMenu> {
    let lang = lienzo_ui_egui::i18n::Lang::from_pref(&app.session.prefs().interface.language);
    let bar = native_menu::plain_layout(&lienzo_ui_egui::menus::menu_items(app), lang).bar;
    let repaint = ctx.clone();
    let menu = GlobalMenu::start(&menus(&bar), move || repaint.request_repaint())?;
    Some(native_menu::NativeMenu::new(Box::new(LinuxMenu { menu })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lienzo_ui_egui::native_menu::{Item, Menu as BarMenu, MenuRole};

    fn item(id: &str, label: &str) -> Node {
        Node::Item(Item { id: id.into(), label: label.into(), shortcut: None, enabled: true, checked: None, role: None })
    }

    #[test]
    fn the_bar_keeps_its_shape_for_the_shared_crate() {
        let bar = MenuBar {
            menus: vec![BarMenu {
                title: "File".into(),
                role: MenuRole::Normal,
                children: vec![
                    item("file.new", "New"),
                    Node::Separator,
                    Node::Submenu { label: "Open Recent".into(), children: vec![item("file.recent.0", "a.lienzo")], role: None },
                ],
            }],
        };
        let out = menus(&bar);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].title, "File");
        assert_eq!(out[0].entries.len(), 3);
        assert!(matches!(&out[0].entries[2], Entry::Submenu(m) if m.title == "Open Recent" && m.entries.len() == 1));
    }

    #[test]
    fn a_check_item_keeps_its_state_and_standard_items_are_left_out() {
        let checked = Node::Item(Item { id: "view.rulers".into(), label: "Rulers".into(), shortcut: None, enabled: false, checked: Some(true), role: None });
        let out = entries(&[checked, Node::Standard(native_menu::Standard::Zoom)]);
        assert_eq!(out.len(), 1);
        assert!(matches!(&out[0], Entry::Action(a) if a.checked == Some(true) && !a.enabled));
    }
}
