mod agent_launch;
mod agents;
mod analytics;
mod audience;
mod cli;
mod clipboard;
/// Public because the standalone relay (src-tauri/relay) uses parts of it the app doesn't.
pub mod collab;
/// The `writan` command, which `main.rs` runs before the app.
pub mod command;
mod defaults;
mod dev_copy;
mod files;
mod frontend;
mod github_star;
mod heic;
mod history;
mod icon;
mod identity;
// Helpers below are called from the macOS launch path. Other targets still
// compile them so the tests run, and nothing else references them.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod launch_services;
#[cfg(target_os = "macos")]
mod menu;
#[cfg(not(windows))]
mod message_box;
pub mod ocr;
mod omarchy;
mod omarchy_icons;
mod open_dialog;
mod popup;
#[cfg(test)]
mod prop_tests;
mod quit;
mod region;
/// Opening files on the person's other computers.
pub mod remote;
mod render_report;
mod services;
mod snap;
mod snapshot;
mod spelling;
mod system_fonts;
pub mod system_ocr;
mod tex;
mod themes;
mod update;
mod window_state;

use std::sync::Mutex;
use std::time::Instant;

use tauri::{Emitter, Manager, RunEvent};

/// Returns true when the process was started by `scripts/perf-desktop.mjs` to measure cold start.
pub(crate) fn is_perf_startup_mode() -> bool {
    std::env::var_os("WRITAN_PERF_STARTUP_FILE")
        .and_then(|v| v.into_string().ok())
        .is_some_and(|s| !s.trim().is_empty())
}

/// Process start timestamp for opt-in desktop startup benchmarks (`WRITAN_PERF_STARTUP_FILE`).
struct PerfStartup {
    started: Instant,
    output_path: Option<String>,
}

#[cfg(target_os = "linux")]
fn current_rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|v| v.split_whitespace().next())
        .and_then(|n| n.parse::<u64>().ok())
}

#[cfg(not(target_os = "linux"))]
fn current_rss_kb() -> Option<u64> {
    None
}

#[tauri::command]
fn perf_report_startup(
    app: tauri::AppHandle,
    state: tauri::State<'_, PerfStartup>,
    web_ms: f64,
) -> Result<(), String> {
    let Some(path) = state.output_path.as_deref() else {
        return Err("perf startup benchmark is not enabled".into());
    };
    let elapsed_ms = state.started.elapsed().as_secs_f64() * 1000.0;
    let payload = serde_json::json!({
        "processToShellMountMs": (elapsed_ms * 10.0).round() / 10.0,
        "webMs": (web_ms * 10.0).round() / 10.0,
        "pid": std::process::id(),
        "rssKb": current_rss_kb(),
    });
    let tmp = format!("{path}.tmp");
    std::fs::write(&tmp, format!("{payload}\n")).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    app.exit(0);
    Ok(())
}

/// Paths the OS asked us to open (Finder "Open With", double-click, CLI args, the file
/// manager's right-click actions) that the frontend hasn't picked up yet. The frontend drains this on startup
/// and whenever it receives an `open-requested` event, so nothing is lost if a
/// file arrives before the webview has finished loading.
#[derive(Default)]
pub struct PendingOpens(pub Mutex<Vec<cli::OpenRequest>>);

impl PendingOpens {
    fn push(&self, paths: impl IntoIterator<Item = cli::OpenRequest>) {
        self.0.lock().unwrap().extend(paths);
    }
}

#[tauri::command]
fn take_pending_opens(state: tauri::State<'_, PendingOpens>) -> Vec<cli::OpenRequest> {
    std::mem::take(&mut *state.0.lock().unwrap())
}

/// Up to 1.1, LaTeX was a plugin that Writan downloaded into its data folder. Deletes what's left
/// of it. Remove in the release after 1.2.
fn clear_downloaded_plugins(app: &tauri::AppHandle) {
    if let Ok(dir) = app.path().app_data_dir() {
        std::thread::spawn(move || drop(std::fs::remove_dir_all(dir.join("plugins"))));
    }
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    // The page has already asked about unsaved changes.
    app.exit(0);
}

pub(crate) fn queue_open(app: &tauri::AppHandle, paths: Vec<cli::OpenRequest>) {
    if !paths.is_empty() {
        app.state::<PendingOpens>().push(paths);
        let _ = app.emit("open-requested", ());
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// WebKit only underlines misspellings while typing when the app opts in (Safari does by
/// default; embedded web views don't). Set the default before the web view starts, unless
/// the user already chose otherwise from a Spelling menu.
#[cfg(target_os = "macos")]
fn enable_spell_checking() {
    use objc2_foundation::{NSString, NSUserDefaults};
    let defaults = NSUserDefaults::standardUserDefaults();
    let key = NSString::from_str("WebContinuousSpellCheckingEnabled");
    if defaults.objectForKey(&key).is_none() {
        defaults.setBool_forKey(true, &key);
    }
}

/// WebView2 runs browser shortcuts before the page can stop them: Ctrl+R and F5 reload the
/// app (losing unsaved work), Ctrl+F opens Edge's find bar. Turn those off; the page still gets
/// every key, and editing keys (copy, paste, undo) keep working.
///
/// Tauri turns WebView2's pinch zoom off, and WebView2 then drops a touchpad pinch before the
/// page sees it, so documents couldn't be pinch-zoomed. Turn it back on: the page gets the
/// pinch as ctrl+wheel and zooms the document itself (`usePinchZoom`), and stops it from
/// scaling the window anywhere else (src/main.tsx). Ctrl+wheel and the zoom keys stay off.
///
/// Both settings apply from the next navigation, which here is the app's first page.
#[cfg(windows)]
fn configure_webview2(window: &tauri::WebviewWindow) {
    let _ = window.with_webview(|webview| unsafe {
        use webview2_com::Microsoft::Web::WebView2::Win32::{
            ICoreWebView2Settings3, ICoreWebView2Settings5,
        };
        use windows_core::Interface;
        let Ok(core) = webview.controller().CoreWebView2() else {
            return;
        };
        let Ok(settings) = core.Settings() else {
            return;
        };
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings3>() {
            let _ = settings.SetAreBrowserAcceleratorKeysEnabled(false);
        }
        if let Ok(settings) = settings.cast::<ICoreWebView2Settings5>() {
            let _ = settings.SetIsPinchZoomEnabled(true);
        }
    });
}

/// A notification from the system, for what needs the person while another app is in front.
#[tauri::command]
fn notify<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    title: String,
    body: String,
) -> Result<(), String> {
    use tauri_plugin_notification::NotificationExt;
    app.notification()
        .builder()
        .title(title)
        .body(body)
        .show()
        .map_err(|e| e.to_string())
}

/// Dark or light for what the system draws in the app: popup menus, message boxes and the web
/// view's own controls. `theme` is None when the app follows the system.
#[tauri::command]
fn set_window_theme<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    theme: Option<String>,
) -> Result<(), String> {
    use tauri::Theme;
    let theme = match theme.as_deref() {
        Some("dark") => Some(Theme::Dark),
        Some("light") => Some(Theme::Light),
        _ => None,
    };
    window.set_theme(theme).map_err(|e| e.to_string())
}

/// With GTK's medium or full hinting, which it has where the desktop doesn't say, WebKitGTK rounds
/// each letter's width to whole pixels, so text on pages and slides is drawn wider or narrower than
/// it was measured. Slight hinting keeps the font's own widths. Set by the app, it holds whatever
/// the desktop says later.
#[cfg(target_os = "linux")]
fn keep_letter_widths() {
    use gtk::prelude::*;
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    // WebKit reads the style only when hinting is on, not when it's unset (-1).
    let hinting = settings.gtk_xft_hinting();
    let unhinted =
        hinting == 0 || hinting == 1 && settings.gtk_xft_hintstyle().as_deref() == Some("hintnone");
    if !unhinted {
        settings.set_gtk_xft_hinting(1);
        settings.set_gtk_xft_hintstyle(Some("hintslight"));
    }
}

pub fn run() {
    let process_start = Instant::now();
    let perf_startup_file = std::env::var("WRITAN_PERF_STARTUP_FILE")
        .ok()
        .filter(|s| !s.trim().is_empty());
    // WebKitGTK's DMA-BUF compositor leaves black rectangles behind on some X11 systems
    // (notably after menus or layered modals close). Use its GL path instead unless the user
    // already chose otherwise.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    #[cfg(target_os = "macos")]
    {
        enable_spell_checking();
        // Captured before an update moves this bundle aside. See `relaunch_in_place`.
        update::remember_bundle();
    }

    let cwd = std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    let args: Vec<String> = std::env::args().collect();
    let cli_paths = cli::opens_from_args(&args, &cwd);
    let default_frontend = args.iter().any(|a| a == frontend::FLAG);

    let builder = tauri::Builder::default();
    // Windows and Linux start a second copy for `writan notes.md` (or the older `workspace` command) or a double-click; it hands
    // its paths to this one and quits. (A Mac sends them to the running app itself.)
    // Skip during opt-in startup benchmarks so measuring cold start doesn't collide with an open app.
    #[cfg(not(target_os = "macos"))]
    let builder = if perf_startup_file.is_none() {
        builder.plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            if args.iter().any(|a| a == frontend::FLAG) {
                frontend::back_to_own(app);
            }
            queue_open(app, cli::opens_from_args(&args, &cwd));
        }))
    } else {
        builder
    };
    // Windows and Linux draw their menu commands in the tab strip instead; a native menu would
    // take a second strip of window chrome. The frontend already owns their shortcuts there.
    #[cfg(target_os = "macos")]
    let builder = builder.menu(menu::build);
    // On Omarchy, Hyprland tiles the window: no window buttons or drag area, and any size.
    #[cfg(target_os = "linux")]
    let tiled = omarchy::current_dir().is_some();
    #[cfg(target_os = "linux")]
    let builder = if tiled {
        builder.plugin(omarchy::tiling_plugin())
    } else {
        builder
    };
    let builder = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init());
    let perf_for_page_load = perf_startup_file.clone();
    let perf_for_setup = perf_startup_file.is_some();
    let app = builder
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .manage(PendingOpens(Mutex::new(cli_paths)))
        .manage(PerfStartup {
            started: process_start,
            output_path: perf_startup_file,
        })
        .on_page_load(move |webview, payload| {
            if webview.label() == "main" {
                match payload.event() {
                    tauri::webview::PageLoadEvent::Started => {
                        frontend::page_started(webview.app_handle());
                        audience::close(webview.app_handle());
                    }
                    tauri::webview::PageLoadEvent::Finished => frontend::page_finished(webview),
                }
            }
            if perf_for_page_load.is_some()
                && payload.event() == tauri::webview::PageLoadEvent::Finished
                && webview.label() == "main"
            {
                let _ = webview.eval(
                    r#"(function(){
                        if (window.__writanPerfSent) return;
                        function send(){
                            if (window.__writanPerfSent) return;
                            window.__writanPerfSent = true;
                            var inv = window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke;
                            if (inv) inv('perf_report_startup', { webMs: performance.now() });
                        }
                        function check(){
                            if (!document.querySelector('.app')) { setTimeout(check, 16); return; }
                            var done = false;
                            var finish = function(){ if (!done) { done = true; send(); } };
                            requestAnimationFrame(finish);
                            setTimeout(finish, 50);
                        }
                        check();
                    })()"#,
                );
            }
        })
        .setup(move |app| {
            #[cfg(target_os = "linux")]
            keep_letter_widths();
            // Before the window loads anything: which interface it loads.
            if !perf_for_setup && !tauri::is_dev() {
                frontend::start(app.handle(), default_frontend);
            }
            if !perf_for_setup {
                themes::watch(app.handle().clone());
                clear_downloaded_plugins(app.handle());
            }
            // A second Writan.app (an old install, a target/ build, a mounted
            // disk image) shows up in Open With as another version. Unregister
            // the others in the background. A dev run has no app bundle, so
            // there is nothing to register.
            #[cfg(target_os = "macos")]
            {
                if !perf_for_setup {
                    let bundle_id = app.config().identifier.clone();
                    let _ = std::thread::Builder::new()
                        .name("launch-services".into())
                        .spawn(move || launch_services::claim_single_open_with_entry(&bundle_id));
                }
                quit::install(app.handle());
                services::install(app.handle());
            }
            let window = window_state::create(app.handle())?;
            audience::follow(&window);
            #[cfg(windows)]
            {
                configure_webview2(&window);
                // The tab strip carries the menus and the window buttons, so the window is one
                // strip tall at the top. Tauri keeps the shadow and the resize edges.
                let _ = window.set_decorations(false);
            }
            #[cfg(target_os = "linux")]
            {
                // Linux has no system menu bar, so the native menu otherwise takes a second strip
                // over the tab bar. The tab strip carries the window controls itself.
                let _ = window.set_decorations(false);
                if tiled {
                    let (width, height) = omarchy::TILED_MIN_SIZE;
                    let _ = window.set_min_size(Some(tauri::LogicalSize::new(width, height)));
                }
            }
            // Hyprland tiles windows without Omarchy too.
            #[cfg(target_os = "linux")]
            let tiled = tiled || std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some();
            #[cfg(not(target_os = "linux"))]
            let tiled = false;
            window_state::show(&window, !perf_for_setup, tiled)?;
            Ok(())
        })
        .on_menu_event(|app, event| {
            // Handled here, so it works whatever the interface's code does.
            if event.id().0 == "default-frontend" {
                frontend::back_to_own(app);
                return;
            }
            if popup::clicked(event.id().0.as_str()) {
                return;
            }
            let _ = app.emit("menu", event.id().0.as_str());
        })
        .invoke_handler(tauri::generate_handler![
            files::read_file,
            files::write_file,
            files::write_file_supports_cas,
            files::rename_file,
            files::path_info,
            files::same_file,
            files::list_dir,
            files::walk_dir,
            files::fetch_bytes,
            github_star::github_starred,
            github_star::github_star,
            history::history_list,
            history::history_read,
            history::history_label,
            history::history_delete,
            history::history_usage,
            history::history_clear_all,
            take_pending_opens,
            perf_report_startup,
            analytics::analytics_send,
            region::system_region,
            render_report::render_report_send,
            heic::decode_heic,
            snapshot::window_snapshot,
            clipboard::clipboard_picture,
            clipboard::clipboard_text,
            cli::cli_status,
            cli::cli_install,
            cli::cli_uninstall,
            quit_app,
            dev_copy::remove_dev_copy,
            update::release_notes,
            update::check_update,
            update::relaunch_in_place,
            update::linux_package,
            update::package_upgrade,
            #[cfg(target_os = "macos")]
            menu::set_menu_shortcuts,
            open_dialog::pick_paths,
            notify,
            popup::popup_menu,
            popup::paste_here,
            #[cfg(not(windows))]
            message_box::has_message_box,
            #[cfg(not(windows))]
            message_box::message_box,
            spelling::spell_check,
            spelling::spell_suggest,
            spelling::spell_learn,
            set_window_theme,
            snap::cover_maximize_button,
            icon::set_app_icon,
            ocr::ocr_list_packs,
            ocr::ocr_download_pack,
            ocr::ocr_cancel_download,
            ocr::ocr_remove_pack,
            ocr::ocr_read_pack,
            system_ocr::ocr_recognize,
            system_ocr::ocr_languages,
            tex::tex_status,
            tex::tex_compile,
            tex::sync::tex_sync,
            tex::tex_cancel,
            tex::tex_forget,
            tex::tex_install,
            tex::tex_uninstall_method,
            tex::tex_uninstall,
            tex::project::tex_project,
            tex::project::tex_symbols,
            tex::project::tex_stale,
            tex::packages::tex_missing_files,
            tex::packages::tex_install_files,
            defaults::default_apps,
            defaults::set_default_apps,
            collab::collab_share,
            collab::collab_unshare,
            collab::collab_paused,
            collab::collab_resume,
            collab::collab_resume_apart,
            collab::collab_ready,
            collab::collab_forget,
                        collab::collab_known,
            collab::collab_reached,
            collab::collab_held,
            collab::collab_follow,
            collab::collab_check_paused,
            collab::collab_answer_paused,
            collab::shared_kept_open,
            collab::shared_kept_unsent,
            collab::shared_kept_back,
                        collab::shared_kept_has_unsent,
            collab::shared_kept_left,
            collab::shared_kept_close,
            collab::shared_kept_check,
            collab::shared_kept_longer,
            collab::collab_find,
            collab::collab_connect,
            collab::collab_connect_p2p,
            collab::collab_cancel_joins,
            collab::collab_publish,
            collab::collab_rotate_code,
            collab::collab_remove,
            collab::collab_approve_join,
            collab::shared::shared_with_me,
            collab::shared::shared_with_me_keep,
            collab::shared::shared_with_me_forget,
            collab::shared::shared_with_me_open,
            collab::shared::shared_with_me_moved,
            collab::collab_send,
            collab::collab_close,
            collab::collab_reset,
            collab::collab_local_network,
            collab::collab_network_settings,
            collab::agents_enable,
            collab::agents_disable,
            collab::agents_set_background,
            collab::agents_tailnet,
            collab::agents_tailnet_set,
            remote::remote_status,
            remote::remote_set_folders,
            remote::remote_share_all,
            remote::remote_set_name,
            remote::remote_forget,
            remote::remote_folders,
            remote::remote_documents,
            remote::pair::remote_pair_show,
            remote::pair::remote_pair_answer,
            remote::pair::remote_pair_stop,
            remote::pair::remote_pair_join,
            remote::pair::remote_pair_agree,
            remote::pair::remote_pair_cancel,
            remote::client::remote_bridge,
            remote::client::remote_events,
            remote::client::remote_watch,
            remote::client::remote_wake,
            remote::client::server_hosts,
            remote::client::server_add,
            remote::client::server_retry,
            remote::client::server_answer,
            remote::client::unsaved_hold,
            remote::client::unsaved_release,
            remote::client::unsaved_base,
            remote::delta::unsaved_diff,
            remote::delta::unsaved_apply,
            remote::delta::unsaved_forget,
            remote::keys::unsaved_key_new,
            remote::keys::unsaved_key,
            remote::keys::unsaved_key_delete,
            remote::keys::unsaved_keys_keep,
            remote::client::remote_bridge_send,
            remote::client::remote_bridge_machines,
            agents::agents_installed,
            agents::agents_install_mcp,
            agents::agents_remove,
            agents::agents_sync,
            agent_launch::agents_launch,
            agent_launch::agents_stop,
            agent_launch::agents_ask,
            system_fonts::system_font,
            themes::themes_read,
            omarchy_icons::omarchy_icon,
            themes::theme_background,
            themes::theme_publish,
            themes::theme_delete,
            frontend::frontend_status,
            frontend::frontend_check,
            frontend::frontend_use,
            frontend::frontend_default,
            frontend::frontend_offer_default,
            frontend::frontend_ready,
            frontend::frontend_error,
            frontend::frontend_source,
        ])
        .build({
            let mut context = tauri::generate_context!();
            frontend::wrap_assets(&mut context);
            context
        })
        .expect("error while building Writan");

    app.run(|app, event| match event {
        // Finder: double-click, "Open With", or dropping files on the Dock icon. The `writan`
        // command opens a request file for `--as docx` (`cli::read_request`).
        #[cfg(target_os = "macos")]
        RunEvent::Opened { urls } => {
            let paths = urls
                .into_iter()
                .filter_map(|url| url.to_file_path().ok())
                .flat_map(|p| {
                    cli::read_request(&p).unwrap_or_else(|| {
                        vec![cli::OpenRequest::plain(p.to_string_lossy().into_owned())]
                    })
                })
                .collect();
            queue_open(app, paths);
        }
        // Clicking the Dock icon with no visible window brings the window back.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows,
            ..
        } => {
            if !has_visible_windows {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        }
        // Quitting pauses what's shared, as closing its tab would, and lets the last usage events go.
        RunEvent::Exit => {
            window_state::save_on_exit(app);
            remote::client::shutdown();
            collab::end_on_exit();
            agent_launch::stop_all();
            #[cfg(target_os = "macos")]
            icon::refresh_dock_on_exit();
            analytics::wait_on_exit();
        }
        _ => {
            let _ = app;
        }
    });
}
