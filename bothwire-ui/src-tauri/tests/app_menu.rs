//! The macOS menu bar holds what AppKit needs from it (gh #362).
//!
//! A webview gets Cmd+V, Cmd+C and Cmd+A from the Edit menu, and Cmd+Q comes
//! from the app menu. Setting a custom menu replaces Tauri's default one, so
//! leaving these out takes the shortcuts away without any error.
//!
//! A plain `main` (`harness = false`): AppKit builds menus on the main thread
//! only, and the test harness runs tests on others.

#[cfg(not(target_os = "macos"))]
fn main() {
    println!("skipped: macOS only");
}

#[cfg(target_os = "macos")]
fn main() {
    use tauri::menu::MenuItemKind;
    use tauri::test::{mock_builder, mock_context, noop_assets};

    let app = mock_builder().build(mock_context(noop_assets())).unwrap();
    let menu = app_lib::build_app_menu(app.handle()).unwrap();

    let menus: Vec<(String, Vec<String>)> = menu
        .items()
        .unwrap()
        .iter()
        .map(|item| {
            let submenu = item.as_submenu_unchecked();
            let items = submenu.items().unwrap();
            let texts = items.iter().filter_map(|item| match item {
                MenuItemKind::MenuItem(i) => Some(i.text().unwrap()),
                MenuItemKind::Predefined(i) => Some(i.text().unwrap()),
                _ => None,
            });
            // "&" marks a Windows access key; a separator has no text.
            let texts = texts
                .map(|t| t.replace('&', ""))
                .filter(|t| !t.is_empty())
                .collect();
            (submenu.text().unwrap(), texts)
        })
        .collect();
    println!("{menus:#?}");

    // The first submenu is the app menu, whatever its title.
    let has = |title: Option<&str>, item: &str| {
        let submenu = match title {
            None => menus.first(),
            Some(title) => menus.iter().find(|(t, _)| t == title),
        };
        let found = submenu.is_some_and(|(_, items)| items.iter().any(|t| t.starts_with(item)));
        assert!(found, "{} has no {item}", title.unwrap_or("the app menu"));
    };
    for item in [
        "About",
        "Services",
        "Hide",
        "Hide Others",
        "Show All",
        "Quit",
    ] {
        has(None, item);
    }
    for item in ["Undo", "Redo", "Cut", "Copy", "Paste", "Select All"] {
        has(Some("Edit"), item);
    }
    for slot in 1..=9 {
        has(Some("Macros"), &format!("Run Macro {slot}"));
    }
    has(Some("Window"), "Minimize");

    // Cmd+W closes the session; the menu's Close Window would claim it as soon
    // as the user gave that action another shortcut, and close every session.
    assert!(menus
        .iter()
        .all(|(_, items)| !items.iter().any(|t| t.starts_with("Close"))));
}
