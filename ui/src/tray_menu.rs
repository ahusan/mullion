use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub struct TrayMenu {
    // Never read directly — kept alive so the tray icon isn't removed when this drops.
    #[allow(dead_code)]
    pub tray_icon: TrayIcon,
    pub show_id: String,
    pub settings_id: String,
    pub quit_id: String,
}

fn placeholder_icon() -> Icon {
    const SIZE: u32 = 32;
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for _ in 0..(SIZE * SIZE) {
        rgba.extend_from_slice(&[0x2e, 0x7d, 0x32, 0xff]);
    }
    Icon::from_rgba(rgba, SIZE, SIZE).expect("valid placeholder icon buffer")
}

pub fn build() -> TrayMenu {
    let menu = Menu::new();
    let show_item = MenuItem::new("Show Vorssaint", true, None);
    let settings_item = MenuItem::new("Settings...", true, None);
    let quit_item = MenuItem::new("Quit", true, None);
    menu.append(&show_item).expect("failed to append tray menu item");
    menu.append(&settings_item).expect("failed to append tray menu item");
    menu.append(&PredefinedMenuItem::separator()).expect("failed to append tray menu separator");
    menu.append(&quit_item).expect("failed to append tray menu item");

    let show_id = show_item.id().0.clone();
    let settings_id = settings_item.id().0.clone();
    let quit_id = quit_item.id().0.clone();

    let tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Vorssaint")
        .with_icon(placeholder_icon())
        .build()
        .expect("failed to create tray icon");

    TrayMenu { tray_icon, show_id, settings_id, quit_id }
}

pub fn menu_event_receiver() -> &'static tray_icon::menu::MenuEventReceiver {
    MenuEvent::receiver()
}
