// SPDX-License-Identifier: AGPL-3.0-or-later

// Explorer opens no console window beside the app, whose closing would end it.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#![forbid(unsafe_code)]

use supersilvia::App;
use supersilvia::app::crashlog;
use supersilvia::kiosk;

fn main() -> eframe::Result {
    // `--check`, `--version` and `--help` answer on the terminal and exit before anything opens
    // a window, logging to stderr alone, so a flag leaves the last run's log as it found it.
    // See `supersilvia::check`.
    let flag = std::env::args()
        .nth(1)
        .filter(|arg| supersilvia::check::is_flag(arg));
    // The keeper of an installation, which starts the show as a process of its own. See
    // `supersilvia::kiosk`.
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_deref() == Some(kiosk::FLAG.as_ref()) {
        supersilvia::platform::console::attach();
        std::process::exit(kiosk::keeper(args));
    }
    // The editor trying its project as an installation: the keeper, and then the editor again.
    if first.as_deref() == Some(kiosk::TRY.as_ref()) {
        std::process::exit(kiosk::try_out(args.next().unwrap_or_default()));
    }
    let kiosk = first.as_deref() == Some(kiosk::SHOW.as_ref());
    if kiosk {
        kiosk::show();
    }
    // A run that was asked for neither joins no terminal, so closing one never ends it.
    if flag.is_some() || std::env::var_os("RUST_LOG").is_some() {
        supersilvia::platform::console::attach();
    }
    if let Some(flag) = flag {
        env_logger::init();
        std::process::exit(supersilvia::check::command_line(&flag).unwrap_or(2));
    }
    // The log file beside stderr, with the last run's ending read out of it first. See
    // `app::crashlog`.
    crashlog::start();
    backtrace_on_panic();
    // The NDI plugin compiled in registered, and the user's NDI runtime looked for, on a
    // thread of its own. See `video::ndi`.
    supersilvia::video::ndi::start();
    // The hardware video encoders tried, on a thread of its own. See `video::hardware`.
    supersilvia::video::hardware::start();

    // Read before the window exists, because the window is one of the things remembered. The
    // one store: eframe's `persistence` feature is off, so no `app.ron` is read or written,
    // and the window, the UI zoom and where each of our own windows was left are all here.
    let prefs = supersilvia::preferences::Store::load(supersilvia::preferences::path());
    let window = prefs.get().window;

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("supersilvia")
        // The app id is what a Wayland desktop matches against `supersilvia.desktop` to
        // find the icon for the task switcher, the dock and the window's own decorations,
        // and it is the name the picture windows already give themselves in
        // `render/picture/thread.rs`. The three have to stay the same string.
        .with_app_id("supersilvia")
        .with_icon(icon())
        .with_inner_size(window.size)
        .with_maximized(window.maximized);
    if kiosk {
        viewport = viewport.with_fullscreen(true).with_decorations(false);
        supersilvia::platform::awake::keep("An installation is running");
    } else if let Some(position) = window.position {
        viewport = viewport.with_position(position);
    }

    // **The one device**, made before the window: on the adapter `render::adapter` picks —
    // the strongest GPU, discrete before integrated, whatever `SUPERSILVIA_ADAPTER` or else
    // Preferences ▸ Performance ▸ Use GPU names instead, and never a software one unless told
    // — with the features the renderer takes. eframe paints through it, the synth draws on it and the
    // picture windows blit on it; a box with no adapter the rule accepts refuses to start and
    // says what it was offered, in a box on the desktop as well as on stderr. See
    // `proposals/wgpu.md`, sections 3 and 4, and `app::gpu` for the precedence.
    let asked = supersilvia::app::gpu::asked(
        &supersilvia::render::adapter::Asked::from_env(),
        &supersilvia::app::gpu::Setting::of(prefs.get()),
    );
    let gpu = match supersilvia::render::Gpu::headless(&asked) {
        Ok(gpu) => gpu,
        Err(why) => {
            log::error!("no GPU to render on: {why}");
            eprintln!("supersilvia: no GPU to render on: {why}");
            crashlog::why(&format!("no GPU to render on: {why}"));
            crashlog::cannot_start(&format!("There is no GPU it can render on.\n\n{why}"));
            std::process::exit(1);
        }
    };
    // Every adapter the instance offered and the one taken, for the Preferences window: the
    // enumeration the pick already made, with no device opened on any other.
    let choice = gpu.choice().cloned();
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            wgpu_setup: eframe::egui_wgpu::WgpuSetup::Existing(
                eframe::egui_wgpu::WgpuSetupExisting {
                    instance: gpu.instance().clone(),
                    adapter: gpu.adapter().clone(),
                    device: gpu.device().clone(),
                    queue: gpu.queue().clone(),
                },
            ),
            ..Default::default()
        },
        // The editor paints flat: no depth and no MSAA, which a picture's blit inside egui's
        // pass assumes of the pass it is drawn in.
        depth_buffer: 0,
        multisampling: 0,
        viewport,
        ..Default::default()
    };

    // `supersilvia friday/` opens a project, `supersilvia friday/workspaces/tunnel.ssw`
    // the project that file is inside, and a loose `.ssw` becomes a project of its own.
    // The only argument there is past the flags above, and the show's own.
    let open = if kiosk { args.next() } else { first }.map(std::path::PathBuf::from);
    // Preferences ▸ Performance's Restart to apply, asked inside the run and acted on after it.
    let restart = supersilvia::app::restart::Restart::default();
    let asked_restart = restart.clone();

    // `eframe::run_native` on Linux, exactly. On macOS eframe runs inside an event loop the
    // picture windows are made in; see `render::picture::run`.
    let ran = supersilvia::render::picture::run(
        "supersilvia",
        options,
        Box::new(move |cc| {
            let mut app = App::new(cc, prefs);
            // The one place the speakers are let open, which they do when something is heard.
            supersilvia::audio::Monitor::shared().enable();
            if kiosk {
                let pulse = kiosk::Pulse::default();
                if let Err(why) = app.show_as_kiosk(&open.unwrap_or_default(), pulse.clone()) {
                    return Err(why.into());
                }
                let ctx = cc.egui_ctx.clone();
                pulse.start(move || {
                    ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Close);
                    ctx.request_repaint();
                });
                crashlog::window_open();
                return Ok(Box::new(app));
            }
            app.use_native_menu(&cc.egui_ctx);
            app.use_gpu_choice(choice);
            app.use_restart(asked_restart);
            app.use_autostart(Box::new(supersilvia::app::installation::Real));
            // Said first, before the recovery question the project below may raise.
            app.notice_last_run(crashlog::last_run());
            match open {
                Some(path) => app.open_argument(&path),
                None => app.open_last_or_untitled(),
            }
            crashlog::window_open();
            Ok(Box::new(app))
        }),
    );
    // The log's last line says how the run ended, for the next launch to read; then a restart
    // asked for starts the next run, the last thing this one does, with everything it held
    // let go of. See `app::restart`.
    match &ran {
        Ok(()) => {
            if restart.asked() {
                log::info!("restarting");
            }
            crashlog::closed();
            if restart.asked() {
                crashlog::release();
            }
            if let Err(e) = restart.relaunch() {
                eprintln!("supersilvia: could not restart: {e}");
            }
        }
        Err(e) => {
            log::error!("{e}");
            crashlog::why(&e.to_string());
            if !crashlog::window_is_open() {
                crashlog::cannot_start(&format!("It could not open its window.\n\n{e}"));
            }
        }
    }
    ran
}

/// A panic prints its backtrace whether or not `RUST_BACKTRACE` is set; where it is set, the
/// standard hook does as it says. Either way the panic and its backtrace are written into the
/// log, every frame with its address, then where this function was loaded, and one on the
/// main thread before the window is up says so in a box on the desktop.
///
/// The AppImage's binary carries no symbols, so there a frame reads `<unknown>`: the
/// addresses and that last line are what `packaging/appimage/symbolize.sh` names the frames
/// from, with the symbols file its build kept.
fn backtrace_on_panic() {
    let standard = std::panic::take_hook();
    let asked = std::env::var_os("RUST_BACKTRACE").is_some();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("<unnamed>");
        let backtrace = std::backtrace::Backtrace::force_capture();
        if asked {
            standard(info);
        } else {
            eprintln!("\nthread '{name}' {info}\nstack backtrace:\n{backtrace}");
        }
        let loaded = backtrace_on_panic as fn() as usize;
        crashlog::panicked(
            &format!("thread '{name}' {info}"),
            &format!(
                "{}\nsymbols: backtrace_on_panic at {loaded:#x}",
                format!("{backtrace:#}").trim_end()
            ),
        );
        if name == "main" && !crashlog::window_is_open() {
            crashlog::cannot_start(&format!("It stopped while starting.\n\n{info}"));
        }
    }));
}

/// The window icon, for the desktops that take one from the process rather than from a
/// `.desktop` file — X11, Windows, and a Wayland compositor speaking `xdg-toplevel-icon`.
///
/// Baked in at 256 rather than read off disk so the binary is still the whole app when it
/// is run out of a build directory. Every other size, and every packaged form of it, is in
/// `assets/icon/`, rendered from the two SVGs there by `scripts/make-icons.py`.
fn icon() -> eframe::egui::IconData {
    const PNG: &[u8] = include_bytes!("../assets/icon/supersilvia-256.png");
    let image = image::load_from_memory(PNG)
        .expect("the icon is compiled in, so it decodes or the build is broken")
        .into_rgba8();
    let (width, height) = image.dimensions();
    eframe::egui::IconData {
        rgba: image.into_raw(),
        width,
        height,
    }
}
