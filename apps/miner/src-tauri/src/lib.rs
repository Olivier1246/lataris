//! Lataris Miner, the Android app that mines Lataris on a phone.
//!
//! The app has no wallet and no keys. It mines solo to a payout address the user pastes, with the light miner
//! (`ltr-light-miner`), in a foreground service ([`native`] is what the service calls; its rules for charging, heat and
//! the battery saver are Kotlin's, `MiningRules.kt`). The page shows the miner's [`controller::Snapshot`] and
//! saves the settings; it opens no port and the app asks for no wallet permission. docs/ANDROID.md, "Lataris Miner".

pub mod adapter;
pub mod controller;
pub mod device;
pub mod native;
pub mod settings;

use std::path::Path;
use std::sync::Arc;

use controller::{Controller, Pinned, Snapshot, StartError};
use device::Device;
use ltr_primitives::Network;
use serde::Serialize;
use settings::{AddressProblem, Settings};
use tauri::Manager;

/// The identifier the page uses for `network`.
pub const fn network_id(network: Network) -> &'static str {
    match network {
        Network::Main => "main",
        Network::Devnet => "devnet",
        Network::Regtest => "regtest",
    }
}

/// An emulator test build's marker, logged (and so present in the library) by a smoke build only; the release check
/// looks for it.
#[cfg(feature = "smoke")]
pub const SMOKE_MARKER: &str = "LATARIS-SMOKE-OVERRIDE";

/// What a smoke build was built to mine on: `LATARIS_SMOKE_PEER=host:port,host:port` and `LATARIS_SMOKE_NETWORK`
/// (`regtest` by default). A build without the `smoke` feature has no such code, so a release cannot be pointed
/// anywhere.
#[cfg(feature = "smoke")]
fn pinned() -> Option<Pinned> {
    let peers = option_env!("LATARIS_SMOKE_PEER")?
        .split(',')
        .map(|p| p.trim().parse().ok())
        .collect::<Option<Vec<_>>>()?;
    let network = match option_env!("LATARIS_SMOKE_NETWORK").unwrap_or("regtest") {
        "regtest" => Network::Regtest,
        "devnet" | "testnet" => Network::Devnet,
        _ => return None,
    };
    log::warn!("{SMOKE_MARKER}: mining on {network:?} through {peers:?} only");
    Some(Pinned { network, peers })
}

/// A release build is pinned to nothing.
#[cfg(not(feature = "smoke"))]
const fn pinned() -> Option<Pinned> {
    None
}

/// The page's answer to a command that can fail: the state now, and what went wrong (a code the page words itself).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Answer {
    /// The state now.
    pub snapshot: Snapshot,
    /// What went wrong: `address_empty`, `address_invalid`, `address_wrong_network`, `core` (the miner could not
    /// start) or `service` (the phone would not start the foreground service).
    pub problem: Option<&'static str>,
}

const fn address_code(p: AddressProblem) -> &'static str {
    match p {
        AddressProblem::Empty => "address_empty",
        AddressProblem::Invalid => "address_invalid",
        AddressProblem::WrongNetwork => "address_wrong_network",
    }
}

/// Ask the phone what it is and tell the controller; a read that fails changes nothing.
async fn read_facts(controller: &Controller, device: &Device) {
    match device.facts().await {
        Ok(facts) => controller.set_facts(facts),
        Err(e) => log::warn!("the phone's facts could not be read: {e}"),
    }
}

/// The page's state (it asks every two seconds).
#[tauri::command]
fn miner_status(controller: tauri::State<'_, Arc<Controller>>) -> Snapshot {
    controller.snapshot()
}

/// Turn mining on: checks the address, keeps the choice, and has the phone start the foreground service, which
/// starts the miner.
#[tauri::command]
async fn miner_start(
    controller: tauri::State<'_, Arc<Controller>>,
    device: tauri::State<'_, Device>,
) -> Result<Answer, String> {
    let problem = match controller.want() {
        Err(StartError::Address(p)) => Some(address_code(p)),
        Err(StartError::Core(_)) => Some("core"),
        Ok(()) => match device.start_service().await {
            Ok(()) => {
                // The person may have just allowed notifications (Android 13 and newer ask at this first start), and
                // a first read of the facts that failed is tried again.
                read_facts(&controller, &device).await;
                None
            }
            Err(e) => {
                log::error!("the foreground service did not start: {e}");
                controller.unwant();
                Some("service")
            }
        },
    };
    Ok(Answer {
        snapshot: controller.snapshot(),
        problem,
    })
}

/// Turn mining off: the choice is kept off, the service ends and the miner stops.
#[tauri::command]
async fn miner_stop(
    controller: tauri::State<'_, Arc<Controller>>,
    device: tauri::State<'_, Device>,
) -> Result<Answer, String> {
    controller.unwant();
    if let Err(e) = device.stop_service().await {
        log::warn!("the foreground service did not stop: {e}");
    }
    // The service stops the miner as it ends; with no service (a host build) this does.
    let c = Arc::clone(&controller);
    tauri::async_runtime::spawn_blocking(move || c.stop_core())
        .await
        .map_err(|e| e.to_string())?;
    Ok(Answer {
        snapshot: controller.snapshot(),
        problem: None,
    })
}

/// Save the settings (the page sends them whole; whether mining is on is not among them).
#[tauri::command]
async fn miner_save_settings(
    controller: tauri::State<'_, Arc<Controller>>,
    settings: Settings,
) -> Result<Answer, String> {
    let c = Arc::clone(&controller);
    let saved = tauri::async_runtime::spawn_blocking(move || c.save_settings(settings))
        .await
        .map_err(|e| e.to_string())?;
    Ok(match saved {
        Ok(snapshot) => Answer {
            snapshot,
            problem: None,
        },
        Err(p) => Answer {
            snapshot: controller.snapshot(),
            problem: Some(address_code(p)),
        },
    })
}

/// Open a block of the miner's network in the phone's browser: only a hash (64 hex digits) is taken, and the address
/// is the app's own.
#[tauri::command]
async fn miner_open_block(
    controller: tauri::State<'_, Arc<Controller>>,
    device: tauri::State<'_, Device>,
    hash: String,
) -> Result<(), String> {
    let url = controller
        .block_url(&hash)
        .ok_or_else(|| "not a block of this network".to_owned())?;
    device.open_url(&url).await
}

/// The Kotlin plugin as app state: the foreground service, the phone's facts and the browser (none if it cannot be
/// loaded: the page then says the miner cannot run; none elsewhere).
fn phone_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("phone")
        .setup(|app, api| {
            #[cfg(target_os = "android")]
            let device = match api.register_android_plugin("org.lataris.miner", "MinerPlugin") {
                Ok(handle) => Device::plugin(handle),
                Err(e) => {
                    log::error!("the phone's plugin is not available: {e}");
                    Device::none()
                }
            };
            #[cfg(not(target_os = "android"))]
            let device = {
                let _ = api;
                Device::none()
            };
            app.manage(device);
            Ok(())
        })
        .build()
}

/// Start the miner's state over `files`.
fn controller_over(files: &Path) -> Arc<Controller> {
    let controller = Controller::new(
        files,
        device::Facts::default(),
        Box::new(adapter::start),
        pinned(),
    );
    // Until the phone has said what it is, nothing is fitted to a guess.
    controller.facts_unread();
    Arc::new(controller)
}

/// The app's entry (Android calls it through the generated activity).
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "android")]
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("lataris-miner"),
    );
    let built = tauri::Builder::default()
        .plugin(phone_plugin())
        .invoke_handler(tauri::generate_handler![
            miner_status,
            miner_start,
            miner_stop,
            miner_save_settings,
            miner_open_block
        ])
        .setup(|app| {
            let files = app.path().app_data_dir()?;
            let controller = controller_over(&files);
            native::install(Arc::clone(&controller));
            app.manage(Arc::clone(&controller));
            // What the phone is, then (only when the user had mining on and left it on) the service again: an
            // update or a restart of the phone ended it, and nothing starts it by itself but this open app.
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let device = handle.state::<Device>();
                read_facts(&controller, &device).await;
                if controller.wanted()
                    && let Err(e) = device.start_service().await
                {
                    log::warn!("the miner was left on, and the service did not start: {e}");
                }
            });
            let window = tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            )
            // The page never leaves the app: a link to the explorer goes through `miner_open_block`.
            .on_navigation(|url| matches!(url.scheme(), "tauri" | "about" | "data") || url.host_str() == Some("tauri.localhost") || url.host_str() == Some("localhost"));
            // The smoke build's test driver talks to the page over the WebView's debugging port.
            #[cfg(feature = "smoke")]
            let window = window.devtools(true);
            window.build()?;
            Ok(())
        })
        .build(tauri::generate_context!());
    match built {
        Ok(app) => app.run(|handle, event| {
            if matches!(event, tauri::RunEvent::Exit)
                && let Some(c) = handle.try_state::<Arc<Controller>>()
            {
                c.stop_core();
            }
        }),
        Err(e) => log::error!("the app could not start: {e}"),
    }
}
