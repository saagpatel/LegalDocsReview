//! The window shows this app and nothing else.

use tauri::{plugin::TauriPlugin, Runtime, Url};

pub fn guard<R: Runtime>() -> TauriPlugin<R> {
    tauri::plugin::Builder::new("stay-home")
        .on_navigation(|_, url| is_own_page(url, tauri::is_dev()))
        .build()
}

fn is_own_page(url: &Url, dev: bool) -> bool {
    match (url.scheme(), url.host_str()) {
        ("tauri", Some("localhost")) => true,
        // Windows serves the app from here.
        ("http" | "https", Some("tauri.localhost")) => true,
        ("http", Some("localhost")) => dev && url.port() == Some(1420),
        _ => url.as_str() == "about:blank",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(url: &str, dev: bool) -> bool {
        is_own_page(&Url::parse(url).unwrap(), dev)
    }

    #[test]
    fn the_app_may_show_its_own_pages() {
        for url in [
            "tauri://localhost/",
            "tauri://localhost/review/1",
            "http://tauri.localhost/",
            "https://tauri.localhost/settings",
            "about:blank",
        ] {
            assert!(allowed(url, false), "{url}");
        }
        assert!(allowed("http://localhost:1420/", true));
    }

    #[test]
    fn nothing_else_may_take_over_the_window() {
        for url in [
            "https://example.com/",
            "http://tauri.localhost.example.com/",
            "tauri://example.com/",
            "http://localhost:8080/",
            "file:///etc/hosts",
            "data:text/html,hi",
            "blob:https://example.com/2f0c",
        ] {
            assert!(!allowed(url, true), "{url}");
        }
        assert!(
            !allowed("http://localhost:1420/", false),
            "only during development"
        );
    }
}
