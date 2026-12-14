//! Widget gallery window wiring: the widget list, the size choices, and the
//! actions that place, resize or remove widgets on the Dashboard canvas.

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::dashboard_ui::{
    add_widget, gallery_selection, load_widgets, open_storage, remove_widget, save_widgets,
    WIDGET_CATALOG,
};
use crate::{DashboardWidgetInfo, GalleryWindow, MainWindow, SettingOption};

/// Reload the gallery's widget list and size tiles from storage.
pub fn refresh(g: &GalleryWindow) {
    let Some(storage) = open_storage() else { return };
    let list = load_widgets(&storage);

    let query = g.get_gallery_query().to_lowercase();
    let matches: Vec<&crate::dashboard_ui::WidgetSpec> = WIDGET_CATALOG
        .iter()
        .filter(|spec| {
            query.is_empty()
                || spec.title.to_lowercase().contains(&query)
                || spec.description.to_lowercase().contains(&query)
        })
        .collect();
    let ids: Vec<&str> = matches.iter().map(|s| s.id).collect();
    let selected = gallery_selection(&ids, &g.get_gallery_selected());
    g.set_gallery_selected(selected.as_str().into());

    // Left pane: every widget, marked when it is on the Dashboard.
    let items: Vec<SettingOption> = matches
        .iter()
        .map(|spec| {
            let present = list.iter().any(|w| w.id == spec.id);
            SettingOption {
                key: spec.id.into(),
                label: if present {
                    format!("{}  ✓", spec.title)
                } else {
                    spec.title.to_string()
                }
                .into(),
                active: spec.id == selected,
            }
        })
        .collect();
    g.set_gallery_list(ModelRc::new(VecModel::from(items)));

    // Right pane: the selected widget's size choices.
    let tiles: Vec<DashboardWidgetInfo> = match WIDGET_CATALOG.iter().find(|s| s.id == selected) {
        Some(spec) => (0..3)
            .map(|size| {
                let present = list.iter().find(|w| w.id == spec.id);
                DashboardWidgetInfo {
                    id: spec.id.into(),
                    title: spec.title.into(),
                    description: spec.description.into(),
                    icon: spec.icon.into(),
                    added: present.is_some_and(|w| w.size == size),
                    present: present.is_some(),
                    size,
                    row: 0,
                    col: size,
                }
            })
            .collect(),
        None => Vec::new(),
    };
    g.set_gallery(ModelRc::new(VecModel::from(tiles)));
}

fn refresh_main(m: &MainWindow) {
    if let Some(storage) = open_storage() {
        crate::dashboard_ui::push_widgets(m, &load_widgets(&storage));
    }
}

/// Wires the Widget gallery window. Call once from `create_main_window`.
pub fn init_gallery(gallery: &GalleryWindow, main: &MainWindow) {
    // Close the window.
    {
        let weak = gallery.as_weak();
        gallery.on_done(move || {
            if let Some(g) = weak.upgrade() {
                let _ = g.hide();
            }
        });
    }

    // Search filters the widget list.
    {
        let weak = gallery.as_weak();
        gallery.on_search_gallery(move || {
            if let Some(g) = weak.upgrade() {
                refresh(&g);
            }
        });
    }

    // Picking a size places the widget (or switches its size) and closes the
    // gallery.
    {
        let weak = gallery.as_weak();
        let main_weak = main.as_weak();
        gallery.on_place_widget(move |id, size| {
            let Some(g) = weak.upgrade() else { return };
            let Some(m) = main_weak.upgrade() else { return };
            let Some(storage) = open_storage() else { return };
            let mut list = load_widgets(&storage);
            if let Some(entry) = list.iter_mut().find(|w| w.id == id.as_str()) {
                if entry.size != size {
                    entry.size = size;
                }
            } else if add_widget(&mut list, id.as_str(), g.get_widget_cell_step()) {
                if let Some(entry) = list.iter_mut().find(|w| w.id == id.as_str()) {
                    entry.size = size;
                }
            }
            if save_widgets(&storage, &list).is_ok() {
                refresh(&g);
                refresh_main(&m);
            }
            let _ = g.hide();
        });
    }

    // Removing a widget from the Dashboard.
    {
        let weak = gallery.as_weak();
        let main_weak = main.as_weak();
        gallery.on_remove_widget(move |id| {
            let Some(g) = weak.upgrade() else { return };
            let Some(m) = main_weak.upgrade() else { return };
            let Some(storage) = open_storage() else { return };
            let mut list = load_widgets(&storage);
            if remove_widget(&mut list, id.as_str()) && save_widgets(&storage, &list).is_ok() {
                refresh(&g);
                refresh_main(&m);
            }
        });
    }

}
