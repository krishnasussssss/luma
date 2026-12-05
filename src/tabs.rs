use crate::url_util::{INTERNAL_NEWTAB_URL, display_url, is_secure_url};
use wry::WebView;

pub type TabId = u64;

/// Represents a browser tab and its lazily-created child WebView.
pub struct Tab {
    pub id: TabId,
    pub title: String,
    pub url: String,
    pub is_loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub webview: Option<WebView>,
}

impl Tab {
    pub fn new(id: TabId, initial_url: String) -> Self {
        let is_new_tab = initial_url == INTERNAL_NEWTAB_URL;
        Self {
            id,
            title: if is_new_tab {
                "New Tab".to_string()
            } else {
                initial_url.clone()
            },
            url: initial_url,
            is_loading: false,
            can_go_back: false,
            can_go_forward: false,
            webview: None,
        }
    }

    pub fn display_url(&self) -> (String, bool) {
        display_url(&self.url)
    }

    pub fn is_secure(&self) -> bool {
        is_secure_url(&self.url)
    }
}

/// Manages open tabs and active tab selection.
pub struct TabManager {
    tabs: Vec<Tab>,
    active_id: TabId,
}

impl TabManager {
    pub fn new(initial_url: String) -> Self {
        let first_id = 1;
        let first_tab = Tab::new(first_id, initial_url);
        Self {
            tabs: vec![first_tab],
            active_id: first_id,
        }
    }

    pub fn active_tab(&self) -> &Tab {
        self.tabs
            .iter()
            .find(|t| t.id == self.active_id)
            .expect("active tab always exists")
    }

    pub fn active_tab_mut(&mut self) -> &mut Tab {
        let active_id = self.active_id;
        self.tabs
            .iter_mut()
            .find(|t| t.id == active_id)
            .expect("active tab always exists")
    }

    pub fn tab_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }
}
