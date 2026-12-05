use serde::{Deserialize, Serialize};

/// Typed commands accepted exclusively from the trusted Lumen toolbar UI WebView.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiCommand {
    Ready,
    Navigate { input: String },
    Back,
    Forward,
    ReloadOrStop,
    DragWindow,
    WindowControl { action: WindowAction },
    ReturnFocusToPage,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WindowAction {
    Minimize,
    MaximizeToggle,
    Close,
}

/// Complete toolbar UI snapshot sent from Rust to the UI WebView.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiState {
    pub tab_title: String,
    pub url: String,
    pub is_new_tab: bool,
    pub is_loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub is_secure: bool,
    pub is_maximized: bool,
    pub theme: &'static str,
    pub reduce_motion: bool,
    pub reduce_transparency: bool,
}

/// Validates that an IPC message came from our trusted UI origin and parses it into `UiCommand`.
pub fn parse_ui_command(origin_uri: &str, body: &str) -> Result<UiCommand, String> {
    if !is_trusted_ui_uri(origin_uri) {
        return Err(format!("Untrusted IPC origin rejected: {origin_uri}"));
    }
    serde_json::from_str::<UiCommand>(body).map_err(|e| format!("Invalid UI command JSON: {e}"))
}

fn is_trusted_ui_uri(uri: &str) -> bool {
    let lower = uri.to_ascii_lowercase();
    lower == "about:blank"
        || lower.starts_with("http://lumen.localhost/")
        || lower.starts_with("https://lumen.localhost/")
        || lower.starts_with("lumen://")
        || lower.starts_with("data:text/html")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_ui_commands() {
        let cmd = parse_ui_command(
            "http://lumen.localhost/toolbar",
            r#"{"type":"navigate","input":"rust-lang.org"}"#,
        )
        .expect("valid command");
        assert_eq!(
            cmd,
            UiCommand::Navigate {
                input: "rust-lang.org".to_string()
            }
        );

        let win = parse_ui_command(
            "lumen://localhost/toolbar",
            r#"{"type":"window_control","action":"minimize"}"#,
        )
        .expect("valid window control");
        assert_eq!(
            win,
            UiCommand::WindowControl {
                action: WindowAction::Minimize
            }
        );
    }

    #[test]
    fn rejects_untrusted_origins_and_bad_json() {
        assert!(parse_ui_command("https://evil.com/", r#"{"type":"back"}"#).is_err());
        assert!(parse_ui_command("http://lumen.localhost/toolbar", r#"{"type":"unknown"}"#).is_err());
    }
}
