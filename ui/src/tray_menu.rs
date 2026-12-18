use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub struct TrayMenu {
    // Never read directly — kept alive so the tray icon isn't removed when this drops.
    #[allow(dead_code)]
    pub tray_icon: TrayIcon,
    pub show_id: String,
    pub settings_id: String,
    pub quit_id: String,
    /// "Keep awake": Off, then each of `keep_awake::CHOICES`, in order.
    pub awake_items: Vec<CheckMenuItem>,
}

impl TrayMenu {
    /// Which Keep awake entry `id` is: 0 for Off, then 1 + its index in
    /// `keep_awake::CHOICES`.
    pub fn awake_choice(&self, id: &str) -> Option<usize> {
        self.awake_items.iter().position(|item| item.id().0 == id)
    }

    /// Ticks entry `choice` alone. Windows toggles a check item on every
    /// click, so this also puts back a tick the user just clicked off.
    pub fn check_awake(&self, choice: usize) {
        for (i, item) in self.awake_items.iter().enumerate() {
            item.set_checked(i == choice);
        }
    }
}

/// The app mark, as raw 32x32 RGBA produced by `assets/generate_icon.py`.
/// Raw pixels rather than the .ico so the tray needs no PNG decoder at
/// startup; the .ico is embedded separately by `build.rs` for Explorer, the
/// taskbar and the installer.
const ICON_SIZE: u32 = 32;
const ICON_RGBA: &[u8] = include_bytes!("../../assets/mullion-32.rgba");

fn app_icon() -> Icon {
    Icon::from_rgba(ICON_RGBA.to_vec(), ICON_SIZE, ICON_SIZE)
        .expect("generated icon is always 32x32 RGBA")
}

pub fn build() -> TrayMenu {
    let menu = Menu::new();
    let show_item = MenuItem::new("Show Mullion", true, None);
    let settings_item = MenuItem::new("Settings...", true, None);
    let quit_item = MenuItem::new("Quit", true, None);
    let awake_menu = Submenu::new("Keep awake", true);
    let awake_items: Vec<CheckMenuItem> = std::iter::once("Off")
        .chain(mullion_core::keep_awake::CHOICES.iter().map(|(label, _)| *label))
        .enumerate()
        .map(|(i, label)| CheckMenuItem::new(label, true, i == 0, None))
        .collect();
    for item in &awake_items {
        awake_menu.append(item).expect("failed to append tray menu item");
    }
    menu.append(&show_item).expect("failed to append tray menu item");
    menu.append(&settings_item).expect("failed to append tray menu item");
    menu.append(&awake_menu).expect("failed to append tray menu item");
    menu.append(&PredefinedMenuItem::separator()).expect("failed to append tray menu separator");
    menu.append(&quit_item).expect("failed to append tray menu item");

    let show_id = show_item.id().0.clone();
    let settings_id = settings_item.id().0.clone();
    let quit_id = quit_item.id().0.clone();

    let tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Mullion")
        .with_icon(app_icon())
        .build()
        .expect("failed to create tray icon");

    TrayMenu { tray_icon, show_id, settings_id, quit_id, awake_items }
}

pub fn menu_event_receiver() -> &'static tray_icon::menu::MenuEventReceiver {
    MenuEvent::receiver()
}
