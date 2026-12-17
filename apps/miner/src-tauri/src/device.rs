//! What the phone tells the app, and what the app asks of it.
//!
//! [`Facts`] are what the phone is: the miner's process reads them itself (Kotlin, `PhoneFacts`) and gives them to its
//! controller through [`crate::link`]. [`Device`] is the window's side, the Kotlin plugin `MinerPlugin` on Android: the
//! private connection to the miner's process, the start and stop of the foreground service, the question about
//! background use, and the browser. Elsewhere (a host build, the tests) there is no phone: nothing is started.

use serde::Deserialize;

use crate::settings::{FAST_MIN_RAM_MB, Limits};

/// What the phone is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Facts {
    /// The cores that are big: the fastest cluster or clusters (0: could not tell).
    pub big_cores: u32,
    /// The phone's memory in MiB (0: could not tell).
    pub ram_mb: u64,
    /// Whether the app may show its notification (Android 13 and newer ask for it).
    pub notifications: bool,
    /// Whether the person has let the app run in the background without Android's battery optimisation ("Allow
    /// background use"). Mining works either way; with it, Android lets the miner come back by itself more often.
    pub background_allowed: bool,
}

impl Default for Facts {
    fn default() -> Self {
        Self {
            big_cores: 0,
            ram_mb: 0,
            notifications: true,
            background_allowed: false,
        }
    }
}

impl Facts {
    /// What a host build knows: its cores, and no memory figure.
    pub fn host() -> Self {
        let cores =
            std::thread::available_parallelism().map_or(2, |n| u32::try_from(n.get()).unwrap_or(2));
        Self {
            big_cores: (cores / 2).max(1),
            ram_mb: 0,
            notifications: true,
            background_allowed: true,
        }
    }

    /// The limits these facts set: threads from one to the big cores (two where the phone could not tell), fast mode
    /// from [`FAST_MIN_RAM_MB`].
    pub fn limits(self) -> Limits {
        Limits {
            max_threads: if self.big_cores == 0 {
                2
            } else {
                self.big_cores
            },
            fast_allowed: self.ram_mb >= FAST_MIN_RAM_MB,
            ram_mb: self.ram_mb,
        }
    }
}

/// The phone's side.
pub struct Device {
    #[cfg(target_os = "android")]
    plugin: Option<tauri::plugin::PluginHandle<tauri::Wry>>,
}

impl Device {
    /// No phone.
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

    /// Run the plugin's `command`, if there is a plugin.
    #[cfg(target_os = "android")]
    async fn run<T: serde::de::DeserializeOwned>(
        &self,
        command: &str,
        args: serde_json::Value,
    ) -> Result<T, String> {
        let p = self
            .plugin
            .as_ref()
            .ok_or_else(|| "the phone's plugin is not loaded".to_owned())?;
        p.run_mobile_plugin_async(command, args)
            .await
            .map_err(|e| e.to_string())
    }

    /// Send the request `op` with `body` to the miner's process over the private connection ([`crate::link`]); its
    /// JSON answer, or an error when the miner's process could not be reached.
    #[cfg(target_os = "android")]
    pub async fn call(&self, op: &str, body: &str) -> Result<String, String> {
        #[derive(serde::Deserialize)]
        struct Reply {
            body: String,
        }
        self.run::<Reply>("call", serde_json::json!({ "op": op, "body": body }))
            .await
            .map(|r| r.body)
    }

    /// Ask for the notification permission (Android 13 and newer, once), then start the foreground service: it starts
    /// the core and keeps the phone awake while it mines. Without the permission it still runs. `open`: the app was
    /// opened with mining left on; otherwise the person pressed Start. Both are the person's own: they begin afresh.
    #[cfg(target_os = "android")]
    pub async fn start_service(&self, open: bool) -> Result<(), String> {
        self.run::<serde_json::Value>("startService", serde_json::json!({ "resume": open }))
            .await
            .map(|_| ())
    }

    /// No service in this build.
    #[cfg(not(target_os = "android"))]
    #[allow(clippy::unused_self)]
    pub fn start_service(&self, open: bool) -> std::future::Ready<Result<(), String>> {
        let _ = open;
        std::future::ready(Ok(()))
    }

    /// The person's Stop, sent to the service itself (when the private connection failed): the service turns mining
    /// off in the miner's process and ends.
    #[cfg(target_os = "android")]
    pub async fn send_stop(&self) -> Result<(), String> {
        self.run::<serde_json::Value>("sendStop", serde_json::json!({}))
            .await
            .map(|_| ())
    }

    /// No service in this build.
    #[cfg(not(target_os = "android"))]
    #[allow(clippy::unused_self)]
    pub fn send_stop(&self) -> std::future::Ready<Result<(), String>> {
        std::future::ready(Ok(()))
    }

    /// Open Android's own question whether the app may run in the background without battery optimisation.
    #[cfg(target_os = "android")]
    pub async fn ask_background(&self) -> Result<(), String> {
        self.run::<serde_json::Value>("askBackgroundUse", serde_json::json!({}))
            .await
            .map(|_| ())
    }

    /// No such question in this build.
    #[cfg(not(target_os = "android"))]
    #[allow(clippy::unused_self)]
    pub fn ask_background(&self) -> std::future::Ready<Result<(), String>> {
        std::future::ready(Ok(()))
    }

    /// Stop the foreground service.
    #[cfg(target_os = "android")]
    pub async fn stop_service(&self) -> Result<(), String> {
        self.run::<serde_json::Value>("stopService", serde_json::json!({}))
            .await
            .map(|_| ())
    }

    /// No service in this build.
    #[cfg(not(target_os = "android"))]
    #[allow(clippy::unused_self)]
    pub fn stop_service(&self) -> std::future::Ready<Result<(), String>> {
        std::future::ready(Ok(()))
    }

    /// Open `url` in the phone's browser.
    #[cfg(target_os = "android")]
    pub async fn open_url(&self, url: &str) -> Result<(), String> {
        self.run::<serde_json::Value>("openUrl", serde_json::json!({ "url": url }))
            .await
            .map(|_| ())
    }

    /// No browser in this build.
    #[cfg(not(target_os = "android"))]
    #[allow(clippy::unused_self)]
    pub fn open_url(&self, url: &str) -> std::future::Ready<Result<(), String>> {
        let _ = url;
        std::future::ready(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_big_cores_are_the_most_threads_and_a_phone_that_cannot_tell_gets_two() {
        let f = |big_cores, ram_mb| Facts {
            big_cores,
            ram_mb,
            notifications: true,
            background_allowed: false,
        };
        assert_eq!(f(4, 0).limits().max_threads, 4);
        assert_eq!(f(1, 0).limits().max_threads, 1);
        assert_eq!(f(0, 0).limits().max_threads, 2);
    }

    #[test]
    fn fast_mode_is_offered_from_seven_gib_which_is_what_an_eight_gb_phone_reports() {
        let fast = |ram_mb| {
            Facts {
                big_cores: 4,
                ram_mb,
                notifications: true,
                background_allowed: false,
            }
            .limits()
            .fast_allowed
        };
        assert!(!fast(0));
        assert!(!fast(5_900));
        assert!(!fast(7_167));
        assert!(fast(7_168));
        assert!(fast(7_500));
        assert!(fast(11_800));
    }

    #[test]
    fn the_plugin_answer_is_read_in_camel_case_and_a_missing_field_takes_its_default() {
        let f: Facts = serde_json::from_str(r#"{"bigCores":4,"ramMb":7600}"#).unwrap_or_default();
        assert_eq!(f.big_cores, 4);
        assert_eq!(f.ram_mb, 7600);
        assert!(f.notifications);
        assert!(!f.background_allowed, "not known: not allowed");
        let g: Facts = serde_json::from_str(r#"{"backgroundAllowed":true}"#).unwrap_or_default();
        assert!(g.background_allowed);
    }
}
