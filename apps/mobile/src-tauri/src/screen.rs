//! Screenshots per screen (docs/ANDROID.md, "Security"): the window carries `FLAG_SECURE` (no
//! screenshot, screen recording or recent-apps picture) while a screen shows or takes secret
//! material, and from the app's start until the page says no secret is on screen.
//!
//! The page says it through one command, `screen_secure`, whose only argument is a boolean: the
//! app's own window alone may call it (`capabilities/main.json`). On Android it reaches the Kotlin
//! plugin `ScreenPlugin`, which changes the flag on the UI thread and never in the smoke build. Every
//! page load turns the flag on again before the page can say anything. Elsewhere (a host build, the
//! tests) there is no window flag, and the command does nothing.

use serde_json::json;

/// The window's screen protection.
pub struct Screen {
    #[cfg(target_os = "android")]
    plugin: Option<tauri::plugin::PluginHandle<tauri::Wry>>,
}

impl Screen {
    /// No plugin: the flag stays as the activity set it (on, outside the smoke build).
    pub const fn none() -> Self {
        Self {
            #[cfg(target_os = "android")]
            plugin: None,
        }
    }

    /// The Kotlin plugin.
    #[cfg(target_os = "android")]
    pub const fn plugin(handle: tauri::plugin::PluginHandle<tauri::Wry>) -> Self {
        Self {
            plugin: Some(handle),
        }
    }

    /// Keep (`true`) or lift (`false`) the protection; answers once the flag is in force. Without the
    /// plugin, an error: the flag was not changed, so it is still on.
    #[cfg(target_os = "android")]
    pub async fn set(&self, secure: bool) -> Result<(), String> {
        let p = self
            .plugin
            .as_ref()
            .ok_or_else(|| "the screen protection cannot be changed: it stays on".to_owned())?;
        p.run_mobile_plugin_async::<serde_json::Value>("setSecure", args(secure))
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// No window flag in this build.
    #[cfg(not(target_os = "android"))]
    #[allow(clippy::unused_self)]
    pub fn set(&self, secure: bool) -> std::future::Ready<Result<(), String>> {
        let _ = args(secure);
        std::future::ready(Ok(()))
    }
}

/// The plugin's argument.
fn args(secure: bool) -> serde_json::Value {
    json!({ "secure": secure })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plugin_is_sent_a_boolean_only() {
        assert_eq!(args(true), json!({ "secure": true }));
        assert_eq!(args(false), json!({ "secure": false }));
    }

    /// The command's argument: a JSON boolean, nothing else.
    #[test]
    fn only_a_boolean_is_accepted() {
        for v in [json!(true), json!(false)] {
            assert!(serde_json::from_value::<bool>(v).is_ok());
        }
        for v in [
            json!("false"),
            json!(0),
            json!(null),
            json!({}),
            json!([false]),
        ] {
            assert!(serde_json::from_value::<bool>(v.clone()).is_err(), "{v}");
        }
    }

    #[tokio::test]
    async fn a_build_without_a_window_flag_does_nothing() {
        assert_eq!(Screen::none().set(false).await, Ok(()));
        assert_eq!(Screen::none().set(true).await, Ok(()));
    }
}
