//! AT-09 (GUI): the CLAP editor embedded in a real native parent window
//! (X11 on Linux, an `HWND` on Windows): API negotiation, create, parent,
//! show, resize, hide, destroy, repeated open/close, destroy with a
//! main-thread callback still pending, and teardown with the editor open.
//!
//! Needs a display (on Linux a real X server, XWayland or Xvfb). Without
//! one the test reports NOT RUN and returns; with `AT_REQUIRE_DISPLAY` set
//! it fails.
#![allow(clippy::unnecessary_mut_passed)] // host extension wrappers differ in which calls take `&mut`
#![cfg(any(target_os = "linux", target_os = "windows"))]

use clack_extensions::gui::{GuiApiType, GuiConfiguration, GuiSize, HostGui, HostGuiImpl, PluginGui, Window};
use clack_host::prelude::*;
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[path = "../../../test-support/host_window.rs"]
mod host_window;
use host_window::HostWindow;

/// The embedding API of this platform and the other platform's (which must
/// be refused).
#[cfg(target_os = "linux")]
const NATIVE: (GuiApiType<'static>, GuiApiType<'static>) = (GuiApiType::X11, GuiApiType::WIN32);
#[cfg(target_os = "windows")]
const NATIVE: (GuiApiType<'static>, GuiApiType<'static>) = (GuiApiType::WIN32, GuiApiType::X11);

fn parent_of(host: &HostWindow) -> Window<'static, '_> {
    #[cfg(target_os = "linux")]
    {
        Window::from_x11_handle(host.id() as _)
    }
    #[cfg(target_os = "windows")]
    {
        Window::from_generic_ptr(GuiApiType::WIN32, host.id() as *mut std::ffi::c_void)
    }
}

#[derive(Default)]
struct Counters {
    callbacks: AtomicU32,
    resize_requests: AtomicU32,
}

struct Shared(Arc<Counters>);

impl<'a> SharedHandler<'a> for Shared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {
        self.0.callbacks.fetch_add(1, Ordering::Relaxed);
    }
}

impl HostGuiImpl for Shared {
    fn resize_hints_changed(&self) {}
    fn request_resize(&self, _new_size: GuiSize) -> Result<(), HostError> {
        self.0.resize_requests.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn request_show(&self) -> Result<(), HostError> {
        Ok(())
    }
    fn request_hide(&self) -> Result<(), HostError> {
        Ok(())
    }
    fn closed(&self, _was_destroyed: bool) {}
}

struct Main;
impl<'a> MainThreadHandler<'a> for Main {}

struct GuiHost;

impl HostHandlers for GuiHost {
    type Shared<'a> = Shared;
    type MainThread<'a> = Main;
    type AudioProcessor<'a> = ();

    fn declare_extensions(builder: &mut HostExtensions<Self>, _shared: &Self::Shared<'_>) {
        builder.register::<HostGui>();
    }
}

fn library_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let path = exe.parent().unwrap().join(if cfg!(windows) { "attractor_clap.dll" } else { "libattractor_clap.so" });
    assert!(path.is_file(), "plugin library not found at {}", path.display());
    path
}

const WAIT: Duration = Duration::from_secs(8);

#[test]
fn editor_embeds_resizes_and_tears_down_in_a_native_parent() {
    let dog = host_window::Watchdog::start("at09_clap_gui", Duration::from_secs(90));
    dog.stage("open the host window");
    let Some(host) = HostWindow::open(1040, 660) else {
        println!("NOT RUN: no display available (set AT_REQUIRE_DISPLAY to make this a failure)");
        return;
    };
    dog.stage("load the plugin library");
    // SAFETY: loads this repository's own freshly built CLAP library.
    let entry = unsafe { PluginEntry::load(library_path()) }.expect("clap_entry");
    let counters = Arc::new(Counters::default());
    let info = HostInfo::new("at-gui-test", "attractor", "https://example.invalid", "0").unwrap();
    let id = CString::new(at_core::CLAP_ID).unwrap();
    let c = counters.clone();
    let mut plugin = PluginInstance::<GuiHost>::new(move |_| Shared(c), |_| Main, &entry, &id, &info).expect("create plugin");

    let gui = plugin.plugin_handle().get_extension::<PluginGui>().expect("gui extension");
    let x11 = GuiConfiguration { api_type: NATIVE.0, is_floating: false };
    {
        let mut h = plugin.plugin_handle();
        assert!(gui.is_api_supported(&mut h, x11), "embedding in the platform's native window must be supported");
        assert!(!gui.is_api_supported(&mut h, GuiConfiguration { api_type: NATIVE.0, is_floating: true }), "floating is not offered");
        assert!(
            !gui.is_api_supported(&mut h, GuiConfiguration { api_type: GuiApiType::WAYLAND, is_floating: false }),
            "native Wayland embedding is not offered"
        );
        assert!(!gui.is_api_supported(&mut h, GuiConfiguration { api_type: NATIVE.1, is_floating: false }));
        assert_eq!(gui.get_preferred_api(&mut h).map(|c| (c.api_type, c.is_floating)), Some((NATIVE.0, false)));
        // Not created yet: nothing to size, parent or show.
        assert!(gui.get_size(&mut h).is_none());
        assert!(gui.show(&mut h).is_err());
    }

    // The host services main-thread callbacks the plugin asked for.
    let pump = |plugin: &mut PluginInstance<GuiHost>, counters: &Counters| {
        if counters.callbacks.swap(0, Ordering::Relaxed) > 0 {
            plugin.call_on_main_thread_callback();
        }
    };

    for round in 0..3 {
        let mut h = plugin.plugin_handle();
        dog.stage(format!("round {round}: gui.create"));
        gui.create(&mut h, x11).expect("gui.create");
        assert!(gui.create(&mut h, x11).is_err(), "double create must fail");
        gui.set_scale(&mut h, 1.0).expect("set_scale");
        assert_eq!(gui.get_size(&mut h), Some(GuiSize { width: 1040, height: 660 }), "initial size");
        assert_eq!((at_editor::INITIAL_SIZE, at_editor::MIN_SIZE), ((1040, 660), (760, 500)));
        assert!(gui.can_resize(&mut h));
        assert_eq!(gui.adjust_size(&mut h, GuiSize { width: 100, height: 100 }), Some(GuiSize { width: 760, height: 500 }), "minimum size");
        assert_eq!(gui.adjust_size(&mut h, GuiSize { width: 1200, height: 800 }), Some(GuiSize { width: 1200, height: 800 }));
        assert_eq!(
            gui.adjust_size(&mut h, GuiSize { width: 90_000, height: 90_000 }),
            Some(GuiSize { width: at_editor::MAX_SIZE.0, height: at_editor::MAX_SIZE.1 }),
            "maximum size"
        );
        dog.stage(format!("round {round}: gui.set_parent (the child window and its OpenGL context are created here)"));
        // SAFETY: the host window outlives the plugin's use of it (destroyed after gui.destroy).
        unsafe { gui.set_parent(&mut h, parent_of(&host)) }.expect("set_parent");
        dog.stage(format!("round {round}: gui.show"));
        gui.show(&mut h).expect("show");
        dog.stage(format!("round {round}: wait for the child window"));

        // A real child window appears inside the host window, visible, at the editor size.
        let appeared = host.wait(WAIT, || pump(&mut plugin, &counters), |hst| hst.child_visible() && hst.child_size() == Some((1040, 660)));
        assert!(
            appeared,
            "round {round}: no visible 1040x660 child in the host window (children {}, size {:?}, visible {})",
            host.child_count(),
            host.child_size(),
            host.child_visible()
        );
        assert_eq!(host.child_count(), 1, "exactly one child window");

        // Optional evidence: AT_EDITOR_SNAPSHOT=<file.png> saves what the X
        // server shows in the embedded editor (needs ImageMagick `import`).
        #[cfg(target_os = "linux")]
        if let (0, Some(path), Some(id)) = (round, std::env::var_os("AT_EDITOR_SNAPSHOT"), host.child_id()) {
            host.wait(Duration::from_millis(1500), || pump(&mut plugin, &counters), |_| false);
            let status = std::process::Command::new("import").arg("-window").arg(format!("0x{id:x}")).arg(&path).status();
            println!("AT-09 CLAP GUI: editor snapshot -> {:?} ({status:?})", path);
        }

        // Host-driven resize.
        dog.stage(format!("round {round}: resize"));
        host.resize(1200, 800);
        let mut h = plugin.plugin_handle();
        gui.set_size(&mut h, GuiSize { width: 1200, height: 800 }).expect("set_size");
        assert!(gui.set_size(&mut h, GuiSize { width: 10, height: 10 }).is_err(), "a size below the minimum must be refused");
        assert!(
            host.wait(WAIT, || pump(&mut plugin, &counters), |hst| hst.child_size() == Some((1200, 800))),
            "round {round}: child did not follow the resize: {:?}",
            host.child_size()
        );
        let mut h = plugin.plugin_handle();
        assert_eq!(gui.get_size(&mut h), Some(GuiSize { width: 1200, height: 800 }));

        // A host window smaller than the editor (a small screen, a host that does not grow): the
        // editor is clipped, keeps its size, and must not flood the host's message loop.
        dog.stage(format!("round {round}: host window smaller than the editor"));
        let flood = host.clip_child_for(Duration::from_millis(600), (640, 400), (1200, 800), || pump(&mut plugin, &counters));
        assert!(
            flood < host_window::CLIPPED_MESSAGES_PER_SECOND * 6 / 10,
            "round {round}: the clipped editor made the host dispatch {flood} messages in 0.6 s"
        );
        assert_eq!(host.child_size(), Some((1200, 800)), "round {round}: clipping changed the editor's size");

        // Hide and show again.
        dog.stage(format!("round {round}: hide and show"));
        let mut h = plugin.plugin_handle();
        gui.hide(&mut h).expect("hide");
        assert!(
            host.wait(WAIT, || pump(&mut plugin, &counters), |hst| !hst.child_visible()),
            "round {round}: child still visible after hide"
        );
        let mut h = plugin.plugin_handle();
        gui.show(&mut h).expect("show again");
        assert!(host.wait(WAIT, || pump(&mut plugin, &counters), |hst| hst.child_visible()), "round {round}: child did not come back");

        // Let it draw a few frames, then destroy: the child is gone.
        host.wait(Duration::from_millis(300), || pump(&mut plugin, &counters), |_| false);
        let mut h = plugin.plugin_handle();
        dog.stage(format!("round {round}: gui.destroy"));
        gui.destroy(&mut h);
        dog.stage(format!("round {round}: wait for the child window to go"));
        assert!(
            host.wait(WAIT, || pump(&mut plugin, &counters), |hst| hst.child_count() == 0),
            "round {round}: child window survived gui.destroy"
        );
        host.resize(1040, 660);
        println!("AT-09 CLAP GUI round {round}: embedded, resized to 1200x800, hidden, shown, destroyed");
        dog.stage(format!("after round {round}"));
    }

    // Destroy while a main-thread callback the window asked for is still pending: the host
    // delivers it after the editor is gone, and nothing is left for it to touch.
    let mut pending = false;
    for round in 0..5 {
        dog.stage(format!("unserviced round {round}: create, parent, show"));
        let mut h = plugin.plugin_handle();
        gui.create(&mut h, x11).unwrap();
        // SAFETY: as above.
        unsafe { gui.set_parent(&mut h, parent_of(&host)) }.unwrap();
        gui.show(&mut h).unwrap();
        // Wait for the child, then a little longer, without servicing any callback request.
        assert!(host.wait(WAIT, || {}, |hst| hst.child_count() > 0), "no child window");
        host.wait(Duration::from_millis(200), || {}, |_| false);
        pending |= counters.callbacks.load(Ordering::Relaxed) > 0;
        dog.stage(format!("unserviced round {round}: gui.destroy"));
        let mut h = plugin.plugin_handle();
        gui.destroy(&mut h);
        dog.stage(format!("unserviced round {round}: late callback and wait for the child window to go"));
        // Whether or not the window had asked, the host now delivers a main-thread callback
        // for an editor that no longer exists (a late one is always possible).
        counters.callbacks.store(0, Ordering::Relaxed);
        plugin.call_on_main_thread_callback();
        assert!(host.wait(WAIT, || pump(&mut plugin, &counters), |hst| hst.child_count() == 0), "child window survived gui.destroy");
    }
    println!(
        "AT-09 CLAP GUI: destroyed five times without servicing callbacks, then a late callback each time (the window had a request pending at a destroy: {pending}); harmless"
    );

    // Teardown with the editor still open: destroying the plugin closes it.
    dog.stage("teardown: create, parent, show");
    let mut h = plugin.plugin_handle();
    gui.create(&mut h, x11).unwrap();
    // SAFETY: as above.
    unsafe { gui.set_parent(&mut h, parent_of(&host)) }.unwrap();
    gui.show(&mut h).unwrap();
    assert!(host.wait(WAIT, || pump(&mut plugin, &counters), |hst| hst.child_count() > 0));
    dog.stage("teardown: destroy the plugin with the editor open");
    drop(plugin);
    dog.stage("teardown: wait for the child window to go");
    assert!(host.wait(WAIT, || {}, |hst| hst.child_count() == 0), "child window survived plugin destruction");
    println!("AT-09 CLAP GUI: plugin destroyed with the editor open; child window removed");
    dog.stage("unload the plugin library and close the host window");
}
