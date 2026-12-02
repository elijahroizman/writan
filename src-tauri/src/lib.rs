// Modules marked `desktop` drive things a phone or tablet doesn't have: menus, the command
// line, default apps, updates, TeX, agents on this computer and the system's spell checker.
#[cfg(desktop)]
mod agents;
mod analytics;
mod cli;
/// Public so `examples/collab_relay.rs` can run the relay without the app.
pub mod collab;
#[cfg(desktop)]
mod defaults;
mod files;
mod history;
#[cfg(desktop)]
mod icon;
// Helpers below are called from the macOS launch path. Other targets still
// compile them so the tests run, and nothing else references them.
#[cfg(desktop)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod launch_services;
#[cfg(desktop)]
mod menu;
pub mod ocr;
#[cfg(desktop)]
mod open_dialog;
mod plugins;
#[cfg(desktop)]
mod quit;
mod render_report;
#[cfg(desktop)]
mod spelling;
#[cfg(desktop)]
mod tex;
mod themes;
#[cfg(desktop)]
mod update;
#[cfg(windows)]
mod window_chrome;

use std::sync::Mutex;

use tauri::{Emitter, Manager, RunEvent};

/// Paths the OS asked us to open (Finder "Open With", double-click, CLI args)
/// that the frontend hasn't picked up yet. The frontend drains this on startup
/// and whenever it receives an `open-requested` event, so nothing is lost if a
/// file arrives before the webview has finished loading.
#[derive(Default)]
pub struct PendingOpens(pub Mutex<Vec<String>>);

impl PendingOpens {
    fn push(&self, paths: impl IntoIterator<Item = String>) {
        self.0.lock().unwrap().extend(paths);
    }
}

#[tauri::command]
fn take_pending_opens(state: tauri::State<'_, PendingOpens>) -> Vec<String> {
    std::mem::take(&mut *state.0.lock().unwrap())
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    // The page has already asked about unsaved changes.
    app.exit(0);
}

/// iOS hands over a document from another app where it is (LSSupportsOpeningDocumentsInPlace),
/// readable and writable only once the app asks for access. The access is kept for the rest of
/// the run, so edits can be saved back to the file.
#[cfg(target_os = "ios")]
#[allow(unused_unsafe)]
fn access_in_place(url: &tauri::Url) {
    use objc2_foundation::{NSString, NSURL};
    let text = NSString::from_str(url.as_str());
    if let Some(file) = unsafe { NSURL::URLWithString(&text) } {
        let _ = unsafe { file.startAccessingSecurityScopedResource() };
    }
}

fn queue_open(app: &tauri::AppHandle, paths: Vec<String>) {
    if !paths.is_empty() {
        app.state::<PendingOpens>().push(paths);
        let _ = app.emit("open-requested", ());
    }
    // A phone or tablet brings the app forward itself when it's asked to open a file.
    #[cfg(desktop)]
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
/// scaling the window anywhere else (`stopWindowZoom`). Ctrl+wheel and the zoom keys stay off.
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

/// The app's chrome colors, for the parts of the window Windows draws (title and menu bars).
/// Other systems draw no bars of their own over the page.
#[tauri::command]
fn set_window_chrome<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    background: String,
    text: String,
    hot: String,
    disabled: String,
    theme: Option<String>,
) -> Result<(), String> {
    #[cfg(windows)]
    return window_chrome::set(window, background, text, hot, disabled, theme);
    #[cfg(target_os = "linux")]
    {
        // GTK uses this for the menu bar, its popups and native controls. The web page's own
        // theme is already set; this keeps the native pieces from fighting it.
        use tauri::Theme;
        let theme = match theme.as_deref() {
            Some("dark") => Some(Theme::Dark),
            Some("light") => Some(Theme::Light),
            _ => None,
        };
        let _ = window.set_theme(theme);
        let _ = (background, text, hot, disabled);
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (window, background, text, hot, disabled, theme);
        Ok(())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // WebKitGTK's DMA-BUF compositor leaves black rectangles behind on some X11 systems
    // (notably after menus or layered modals close). Use its GL path instead unless the user
    // already chose otherwise.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    #[cfg(target_os = "macos")]
    enable_spell_checking();
    // Captured before an update moves this bundle aside. See `relaunch_in_place`.
    #[cfg(target_os = "macos")]
    update::remember_bundle();

    let cwd = std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cli_paths = cli::paths_from_args(&std::env::args().collect::<Vec<_>>(), &cwd);

    let builder = tauri::Builder::default();
    // Windows and Linux start a second copy for `writan notes.md` (or the older `workspace` command) or a double-click; it hands
    // its paths to this one and quits. (A Mac sends them to the running app itself.)
    #[cfg(all(desktop, not(target_os = "macos")))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
        queue_open(app, cli::paths_from_args(&args, &cwd));
    }));
    // Linux draws its menu commands in the tab strip instead; attaching the GTK menu would
    // take a second strip of window chrome. The frontend already owns Linux shortcuts there.
    #[cfg(all(desktop, not(target_os = "linux")))]
    let builder = builder.menu(menu::build);
    // Window sizes, updates and restarting are desktop things. A phone's app store updates it.
    #[cfg(desktop)]
    let builder = builder
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .on_menu_event(|app, event| {
            let _ = app.emit("menu", event.id().0.as_str());
        });
    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(PendingOpens(Mutex::new(cli_paths)))
        // Reading plugin files is disk I/O: answer off the thread that asked.
        .register_asynchronous_uri_scheme_protocol("wsplugin", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(plugins::serve(&app, &request))
            });
        })
        .setup(|app| {
            themes::watch(app.handle().clone());
            // A second Writan.app (an old install, a target/ build, a mounted
            // disk image) shows up in Open With as another version. Unregister
            // the others in the background. A dev run has no app bundle, so
            // there is nothing to register.
            #[cfg(target_os = "macos")]
            {
                let bundle_id = app.config().identifier.clone();
                let _ = std::thread::Builder::new()
                    .name("launch-services".into())
                    .spawn(move || launch_services::claim_single_open_with_entry(&bundle_id));
                quit::install(app.handle());
            }
            #[cfg(windows)]
            if let Some(window) = app.get_webview_window("main") {
                configure_webview2(&window);
            }
            #[cfg(target_os = "linux")]
            if let Some(window) = app.get_webview_window("main") {
                // Linux has no system menu bar, so the native menu otherwise takes a second strip
                // over the tab bar. The tab strip carries the window controls itself.
                let _ = window.set_decorations(false);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            files::read_file,
            files::write_file,
            files::write_file_supports_cas,
            files::path_info,
            files::list_dir,
            files::walk_dir,
            files::fetch_bytes,
            history::history_list,
            history::history_read,
            history::history_label,
            history::history_delete,
            history::history_usage,
            history::history_clear_all,
            take_pending_opens,
            analytics::analytics_send,
            render_report::render_report_send,
            #[cfg(desktop)]
            cli::cli_status,
            #[cfg(desktop)]
            cli::cli_install,
            #[cfg(desktop)]
            cli::cli_uninstall,
            quit_app,
            #[cfg(desktop)]
            update::release_notes,
            #[cfg(desktop)]
            update::check_update,
            #[cfg(desktop)]
            update::relaunch_in_place,
            #[cfg(desktop)]
            update::linux_package,
            #[cfg(desktop)]
            update::package_upgrade,
            #[cfg(desktop)]
            menu::set_menu_shortcuts,
            #[cfg(desktop)]
            open_dialog::pick_paths,
            #[cfg(desktop)]
            spelling::spell_check,
            #[cfg(desktop)]
            spelling::spell_suggest,
            #[cfg(desktop)]
            spelling::spell_learn,
            set_window_chrome,
            #[cfg(desktop)]
            icon::set_app_icon,
            plugins::installed_plugins,
            plugins::install_plugin,
            plugins::remove_plugin,
            ocr::ocr_list_packs,
            ocr::ocr_download_pack,
            ocr::ocr_cancel_download,
            ocr::ocr_remove_pack,
            ocr::ocr_read_pack,
            #[cfg(desktop)]
            tex::tex_status,
            #[cfg(desktop)]
            tex::tex_compile,
            #[cfg(desktop)]
            tex::tex_forget,
            #[cfg(desktop)]
            tex::tex_install,
            #[cfg(desktop)]
            tex::tex_uninstall_method,
            #[cfg(desktop)]
            tex::tex_uninstall,
            #[cfg(desktop)]
            defaults::default_apps,
            #[cfg(desktop)]
            defaults::set_default_apps,
            collab::collab_share,
            collab::collab_unshare,
            collab::collab_find,
            collab::collab_connect,
            collab::collab_connect_p2p,
            collab::collab_cancel_joins,
            collab::collab_publish,
            collab::collab_rotate_code,
            collab::collab_approve_join,
            collab::collab_send,
            collab::collab_close,
            collab::collab_reset,
            collab::collab_local_network,
            collab::collab_network_settings,
            collab::agents_enable,
            collab::agents_disable,
            #[cfg(desktop)]
            agents::agents_installed,
            #[cfg(desktop)]
            agents::agents_install_mcp,
            #[cfg(desktop)]
            agents::agents_install_skill,
            #[cfg(desktop)]
            agents::agents_remove,
            #[cfg(desktop)]
            agents::agents_sync,
            themes::themes_read,
            themes::theme_background,
            themes::theme_publish,
            themes::theme_delete,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Writan");

    app.run(|app, event| match event {
        // Finder: double-click, "Open With", or dropping files on the Dock icon.
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        // On iOS also writan:// links (Scan in Control Centre), which the page handles as they are.
        RunEvent::Opened { urls } => {
            let paths = urls
                .into_iter()
                .filter_map(|url| match url.scheme() {
                    "writan" => Some(url.to_string()),
                    _ => {
                        #[cfg(target_os = "ios")]
                        access_in_place(&url);
                        url.to_file_path()
                            .ok()
                            .map(|p| p.to_string_lossy().into_owned())
                    }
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
        // Quitting ends what's shared, as stopping would, and lets the last usage events go.
        RunEvent::Exit => {
            collab::end_on_exit();
            analytics::wait_on_exit();
        }
        _ => {
            let _ = app;
        }
    });
}
