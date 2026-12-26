//! The video engine: libmpv, loaded at run time with zero-copy OpenGL rendering on `Glow`
//! (automatically falling back to software `"sw"` rendering on `wgpu` or if GL init fails).

use crate::bridge::Pass;
use crate::locks::{Condvar, Mutex};
use crate::net::Rule;
use crate::stream::Order;
use crate::util::MayFail;
use eframe::egui::{
    Color32, ColorImage, Context, TextureHandle, TextureId, TextureOptions, ViewportId,
};
use eframe::glow::{self, HasContext};
use std::collections::HashMap;
use std::ffi::{c_char, c_double, c_int, c_ulong, c_void, CStr, CString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Once, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct OpenglInitParams {
    get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    get_proc_address_ctx: *mut c_void,
    /// Only versions 0.32 to 0.34 read this, and they crash when it is missing. Later ones never
    /// look at it.
    extra_exts: *const c_char,
}

#[repr(C)]
struct OpenglFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct EventProperty {
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct EventEndFile {
    reason: c_int,
    error: c_int,
}

const FMT_STRING: c_int = 1;
const FMT_FLAG: c_int = 3;
const FMT_DOUBLE: c_int = 5;

const MPV_RENDER_PARAM_INVALID: c_int = 0;
const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;
const MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;

type Handle = *mut c_void;
pub type GetProcAddress = Arc<dyn Fn(&CStr) -> *const c_void + Send + Sync>;

#[derive(Clone)]
pub struct GlInit {
    /// Current on the thread that draws the app from its start to its end, as there is only one
    /// window. Players are made and dropped on that thread.
    pub gl: Arc<glow::Context>,
    pub get_proc_address: GetProcAddress,
}

/// The engine's functions, as mpv's client.h, render.h and stream_cb.h declare them.
#[derive(Clone, Copy)]
struct Fns {
    create: unsafe extern "C" fn() -> Handle,
    initialize: unsafe extern "C" fn(Handle) -> c_int,
    set_option_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    set_property_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    command: unsafe extern "C" fn(Handle, *const *const c_char) -> c_int,
    command_async: unsafe extern "C" fn(Handle, u64, *const *const c_char) -> c_int,
    observe: unsafe extern "C" fn(Handle, u64, *const c_char, c_int) -> c_int,
    wait_event: unsafe extern "C" fn(Handle, c_double) -> *mut Event,
    wakeup: unsafe extern "C" fn(Handle),
    error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    get_property_string: unsafe extern "C" fn(Handle, *const c_char) -> *mut c_char,
    free: unsafe extern "C" fn(*mut c_void),
    terminate: unsafe extern "C" fn(Handle),
    render_create: unsafe extern "C" fn(*mut Handle, Handle, *mut RenderParam) -> c_int,
    render_callback:
        unsafe extern "C" fn(Handle, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void),
    render_update: unsafe extern "C" fn(Handle) -> u64,
    render: unsafe extern "C" fn(Handle, *mut RenderParam) -> c_int,
    render_free: unsafe extern "C" fn(Handle),
    add_stream: crate::stream::AddFn,
}

fn load_fns() -> Result<Fns, String> {
    static FNS: OnceLock<Result<Fns, String>> = OnceLock::new();
    FNS.get_or_init(load_fns_uncached).clone()
}

/// Loads the engine on a thread of its own, for when a player will be needed in a moment. That
/// takes about 50 ms the first time, in which the window would stand still.
pub fn get_ready() {
    static ASKED: Once = Once::new();
    ASKED.call_once(|| {
        std::thread::spawn(|| load_fns().may_fail("the player that needs it says so"));
    });
}

fn load_fns_uncached() -> Result<Fns, String> {
    let names = [
        "libmpv.so.2",
        "libmpv.so",
        "libmpv.so.1",
        "libmpv-2.dll",
        "mpv-2.dll",
        "libmpv.2.dylib",
        "/opt/homebrew/lib/libmpv.2.dylib",
        "/usr/local/lib/libmpv.2.dylib",
    ];
    for name in names {
        // SAFETY: this runs the start-up code of the library, which is the computer's own mpv, found
        // the way any program finds it. Nobody else can choose the name.
        let Ok(lib) = (unsafe { libloading::Library::new(name) }) else {
            continue;
        };
        // The engine stays loaded for the life of the program, and so do the functions below.
        let lib: &'static libloading::Library = Box::leak(Box::new(lib));
        macro_rules! sym {
            ($n:literal) => {
                // SAFETY: the types in `Fns` are those of the same names in mpv's client.h, render.h
                // and stream_cb.h.
                *unsafe { lib.get($n) }.map_err(|e| format!("The video engine is too old: {e}"))?
            };
        }
        let version: unsafe extern "C" fn() -> c_ulong = sym!(b"mpv_client_api_version\0");
        // SAFETY: it takes nothing and may be called at any time.
        if !new_enough(unsafe { version() }) {
            return Err("The video engine (mpv) on this computer is too old. Update it and start the app again.".into());
        }
        return Ok(Fns {
            create: sym!(b"mpv_create\0"),
            initialize: sym!(b"mpv_initialize\0"),
            set_option_string: sym!(b"mpv_set_option_string\0"),
            set_property_string: sym!(b"mpv_set_property_string\0"),
            command: sym!(b"mpv_command\0"),
            command_async: sym!(b"mpv_command_async\0"),
            observe: sym!(b"mpv_observe_property\0"),
            wait_event: sym!(b"mpv_wait_event\0"),
            wakeup: sym!(b"mpv_wakeup\0"),
            error_string: sym!(b"mpv_error_string\0"),
            get_property_string: sym!(b"mpv_get_property_string\0"),
            free: sym!(b"mpv_free\0"),
            terminate: sym!(b"mpv_terminate_destroy\0"),
            render_create: sym!(b"mpv_render_context_create\0"),
            render_callback: sym!(b"mpv_render_context_set_update_callback\0"),
            render_update: sym!(b"mpv_render_context_update\0"),
            render: sym!(b"mpv_render_context_render\0"),
            render_free: sym!(b"mpv_render_context_free\0"),
            add_stream: sym!(b"mpv_stream_cb_add_ro\0"),
        });
    }
    Err("The video engine (mpv) isn't installed on this computer. Install the \"mpv\" package and start the app again.".into())
}

/// Whether an engine with this version of its interface can be used. Before 1.106, its place for
/// what `stream.rs` answers was smaller, and the answer would overwrite what lies behind it.
fn new_enough(version: c_ulong) -> bool {
    version >= (1 << 16 | 106)
}

#[derive(Clone, Debug)]
pub struct Status {
    pub loaded: bool,
    pub pos: f64,
    pub dur: f64,
    pub paused: bool,
    pub buffering: bool,
    pub cached_to: f64,
    /// The oldest moment of a livestream that can still be gone back to.
    pub cached_from: Option<f64>,
    pub ended: bool,
    pub width: f64,
    pub height: f64,
    pub error: Option<String>,
    /// `error` says why HomeTube itself refused this, in words for the person.
    pub refused: bool,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            loaded: false,
            pos: 0.0,
            dur: 0.0,
            paused: false,
            buffering: false,
            cached_to: 0.0,
            cached_from: None,
            ended: false,
            width: 16.0,
            height: 9.0,
            error: None,
            refused: false,
        }
    }
}

/// The only addresses that a video or a list of its pieces may lead to: they all use the proxy.
const KINDS_OF_ADDRESSES: &str = "protocol_whitelist=[http,https,tcp,tls,httpproxy,crypto,data]";

/// What the engine says about the video, by the names it has for it.
pub type Facts = HashMap<&'static str, String>;

/// What "Stats for nerds" shows of it.
const FACTS: [&str; 16] = [
    "video-params/w",
    "video-params/h",
    "video-params/colormatrix",
    "video-params/gamma",
    "container-fps",
    "video-format",
    "video-bitrate",
    "audio-codec-name",
    "audio-bitrate",
    "audio-params/samplerate",
    "audio-params/hr-channels",
    "hwdec-current",
    "frame-drop-count",
    "decoder-frame-drop-count",
    "cache-speed",
    "demuxer-cache-duration",
];

struct Shared {
    status: Mutex<Status>,
    facts: Mutex<Facts>,
    frame: Mutex<Option<ColorImage>>,
    frame_no: AtomicU64,
    want: Mutex<[usize; 2]>,
    wake: Mutex<bool>,
    wake_cv: Condvar,
    gl_dirty: AtomicBool,
    live: AtomicBool,
    /// Whether its tab is the one on screen. The others play on without drawing.
    shown: AtomicBool,
    /// The window it is in.
    window: Mutex<ViewportId>,
    rule: Mutex<Rule>,
    /// The way for whatever the engine fetches by itself.
    pass: Result<Pass, String>,
    ctx: Context,
    quit: AtomicBool,
    /// How often something new was to be played, or nothing any more.
    loads: AtomicU64,
}

impl Shared {
    /// Whether what the engine says now is about the last video it was given. To be asked while
    /// `status` is held.
    fn is_newest(&self, begun: u64) -> bool {
        self.loads.load(Ordering::SeqCst) == begun
    }

    fn poke(&self) {
        *self.wake.lock() = true;
        self.wake_cv.notify_one();
    }
}

/// # Safety
/// `data` has to be a `Shared` that lives until this callback is taken away again. The engine calls
/// it from threads of its own.
unsafe extern "C" fn on_render_update(data: *mut c_void) {
    // SAFETY: what this function asks for. `Shared` may be used from several threads.
    let shared = unsafe { &*(data as *const Shared) };
    shared.poke();
}

/// # Safety
/// As for `on_render_update`.
unsafe extern "C" fn on_gl_render_update(data: *mut c_void) {
    // SAFETY: what this function asks for. `Shared` may be used from several threads.
    let shared = unsafe { &*(data as *const Shared) };
    shared.gl_dirty.store(true, Ordering::Release);
    if shared.shown.load(Ordering::Relaxed) {
        draw_once(&shared.ctx, *shared.window.lock());
    }
}

/// Has the window drawn for a new picture. Asked without a delay, egui always draws a second time, so
/// that a click settles; for every picture of a video that would be twice the work.
fn draw_once(ctx: &Context, window: ViewportId) {
    ctx.request_repaint_after_for(Duration::from_nanos(1), window);
}

/// # Safety
/// `ctx` has to be null or a `GetProcAddress`, and `name` null or a text that ends with a zero.
unsafe extern "C" fn gl_proc_trampoline(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    if ctx.is_null() || name.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: neither is null, and the rest is what this function asks for. `init_gl_render` gives
    // the box that `GlState` keeps for as long as the engine draws, and mpv the name.
    let (f, cname) = unsafe { (&*(ctx as *const GetProcAddress), CStr::from_ptr(name)) };
    f(cname) as *mut c_void
}

/// An engine, or what draws its pictures in software, on its way into a thread.
#[derive(Clone, Copy)]
struct Ptr(Handle);
// SAFETY: neither belongs to a thread. client.h, "Multithreading": the client API is thread-safe,
// except that only one thread may wait for events, which is `event_loop`. render.h, "Threading":
// drawing may happen on any thread, but only on one at a time, which is `render_loop`.
unsafe impl Send for Ptr {}
impl Ptr {
    /// With this a thread takes the whole `Ptr` along, not only the bare address in it.
    fn get(self) -> Handle {
        self.0
    }
}

struct GlState {
    gl: Arc<glow::Context>,
    /// Only for the thread that made it, because of OpenGL. A bare address can't go to another.
    render: Handle,
    fbo: glow::Framebuffer,
    tex: glow::Texture,
    tex_id: Option<TextureId>,
    size: [usize; 2],
    has_frame: bool,
    /// Keeps the closure alive for the lifetime of `mpv_render_context`.
    _proc_box: Box<GetProcAddress>,
}

pub struct Player {
    fns: Fns,
    handle: Ptr,
    shared: Arc<Shared>,
    /// To `ask_loop`; none once the player goes.
    asks: Option<Sender<Ask>>,
    threads: Vec<JoinHandle<()>>,
    gl_state: Option<GlState>,
    seen: u64,
    order: Mutex<Order>,
}

/// The engine raises its volume to the third power, so half of it would be an eighth of the
/// sound. This undoes that: half the slider is half the sound, and 2.0 is twice as much.
fn engine_volume(slider: f32) -> f64 {
    100.0 * f64::from(slider.max(0.0)).cbrt()
}

fn c(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

/// `handle` has to be an engine that has started and hasn't ended.
fn set_property(fns: Fns, handle: Handle, name: &CStr, value: &CStr) {
    // SAFETY: only `Player` and its threads call this, between starting its engine and ending it.
    // mpv copies both texts.
    unsafe { (fns.set_property_string)(handle, name.as_ptr(), value.as_ptr()) };
}

/// What a player wants from its engine.
enum Ask {
    Set(CString, CString),
    /// A command, and whether to wait until it is done.
    Run(Vec<CString>, bool),
    /// Something new to play. The engine answers with the number once it knows about it.
    Load(CString, u64),
    /// What it can say about the video now.
    Facts(Arc<Shared>),
    /// The engine knows by now that this one is over.
    Ended(Order),
}

/// Passes on what a player wants, one after the other, until the player goes. The engine answers
/// some of it only once its last picture was drawn. If the thread that draws waited for that
/// itself, both would stand still until the engine gives up after 0.2 seconds (see "Threading" in
/// render.h).
fn ask_loop(asks: Receiver<Ask>, quit: impl Fn() -> bool, mut pass_on: impl FnMut(Ask)) {
    for ask in asks {
        // Whoever waits for a server has to be let go also at the end.
        if !quit() || matches!(ask, Ask::Ended(_)) {
            pass_on(ask);
        }
    }
}

/// `handle` has to be an engine that has started and hasn't ended.
fn pass_on(fns: Fns, handle: Handle, ask: Ask) {
    match ask {
        Ask::Set(name, value) => set_property(fns, handle, &name, &value),
        Ask::Run(args, wait) => {
            let mut list: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
            list.push(std::ptr::null());
            // SAFETY: the engine runs. The list ends with null, its texts live in `args` until
            // after the call, and mpv copies them, also when it carries this out later.
            unsafe {
                if wait {
                    (fns.command)(handle, list.as_ptr());
                } else {
                    (fns.command_async)(handle, 0, list.as_ptr());
                }
            }
        }
        Ask::Load(url, number) => {
            let list = [
                c"loadfile".as_ptr(),
                url.as_ptr(),
                c"replace".as_ptr(),
                std::ptr::null(),
            ];
            // SAFETY: as above.
            unsafe { (fns.command_async)(handle, number, list.as_ptr()) };
        }
        Ask::Facts(shared) => {
            let all = FACTS
                .iter()
                .filter_map(|n| Some((*n, property(fns, handle, n)?)));
            let all: Facts = all.collect();
            *shared.facts.lock() = all;
        }
        Ask::Ended(order) => order.give_up(),
    }
}

/// `handle` as for `pass_on`. Nothing if the engine doesn't know it, or not now.
fn property(fns: Fns, handle: Handle, name: &str) -> Option<String> {
    let name = c(name);
    // SAFETY: the engine runs. What it gives back is null or a text that ends with a zero and is ours
    // until it is freed, which happens once, after it was copied.
    unsafe {
        let text = (fns.get_property_string)(handle, name.as_ptr());
        if text.is_null() {
            return None;
        }
        let own = CStr::from_ptr(text).to_string_lossy().into_owned();
        (fns.free)(text.cast());
        Some(own)
    }
}

impl Player {
    /// `fonts` is a folder with fonts for the subtitles, besides the computer's own.
    pub fn new(
        ctx: &Context,
        silent: bool,
        gl_init: Option<&GlInit>,
        fonts: &Path,
    ) -> Result<Self, String> {
        let fonts = fonts.to_string_lossy();
        let hwdec = if gl_init.is_some() {
            "auto-safe"
        } else {
            "auto-copy-safe"
        };
        let mut options = vec![
            ("config", "no"),
            ("vo", "libmpv"),
            ("idle", "yes"),
            ("keep-open", "yes"),
            ("hwdec", hwdec),
            ("ytdl", "no"),
            ("osc", "no"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("terminal", "no"),
            ("cache", "yes"),
            ("demuxer-max-bytes", "48MiB"),
            ("demuxer-max-back-bytes", "16MiB"),
            ("demuxer-readahead-secs", "25"),
            ("vd-lavc-threads", "4"),
            ("network-timeout", "30"),
            ("sub-auto", "no"),
            ("sub-fonts-dir", &*fonts),
            ("sub-font", "Roboto"),
            ("sub-font-size", "40"),
            ("sub-border-size", "0"),
            ("sub-shadow-offset", "0"),
            ("sub-border-style", "background-box"),
            ("sub-back-color", "#BF080808"),
            ("audio-client-name", "HomeTube"),
            ("volume-max", "100"),
        ];
        if silent {
            options.push(("ao", "null"));
        }
        Self::new_with_options(ctx, options, gl_init, [640, 360])
    }

    pub fn new_preview(ctx: &Context) -> Result<Self, String> {
        let options = vec![
            ("config", "no"),
            ("vo", "libmpv"),
            ("idle", "yes"),
            ("keep-open", "yes"),
            ("hwdec", "auto-copy-safe"),
            ("ytdl", "no"),
            ("osc", "no"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("terminal", "no"),
            ("ao", "null"),
            ("aid", "no"),
            ("sid", "no"),
            ("mute", "yes"),
            ("loop-file", "inf"),
            ("cache", "yes"),
            ("demuxer-max-bytes", "8MiB"),
            ("demuxer-max-back-bytes", "2MiB"),
            ("demuxer-readahead-secs", "6"),
            ("vd-lavc-threads", "2"),
            ("network-timeout", "15"),
        ];
        Self::new_with_options(ctx, options, None, [480, 270])
    }

    fn new_with_options(
        ctx: &Context,
        options: Vec<(&str, &str)>,
        gl_init: Option<&GlInit>,
        initial_want: [usize; 2],
    ) -> Result<Self, String> {
        let fns = load_fns()?;
        // SAFETY: it may be called at any time. It gives null when it can't start, seen to below.
        let handle = unsafe { (fns.create)() };
        if handle.is_null() {
            return Err("The video engine didn't start.".into());
        }
        // A server can send a plain list of addresses instead of a video. The engine would follow
        // it to kinds of addresses that know no proxy. FFmpeg's own reader takes videos and live
        // streams, but no such lists.
        let one_reader = [
            ("demuxer", "lavf"),
            ("audio-demuxer", "lavf"),
            ("demuxer-lavf-o", KINDS_OF_ADDRESSES),
        ];
        for (k, v) in options.into_iter().chain(one_reader) {
            // SAFETY: `handle` is the engine from above. mpv copies both texts, which live until the
            // end of this line.
            unsafe { (fns.set_option_string)(handle, c(k).as_ptr(), c(v).as_ptr()) };
        }
        // SAFETY: `handle` is the engine from above, and this is the only time it is started.
        if unsafe { (fns.initialize)(handle) } < 0 {
            // SAFETY: nothing else has the handle yet, and it isn't used again.
            unsafe { (fns.terminate)(handle) };
            return Err("The video engine didn't start.".into());
        }
        // SAFETY: that is the function it asks for, and the engine has just started.
        unsafe { crate::stream::teach(fns.add_stream, handle) };

        // Until it is told otherwise, it stays away from YouTube.
        let rule = Rule::default();
        let pass = Pass::new(&rule);
        if let Ok(p) = &pass {
            set_property(fns, handle, c"http-proxy", &c(&p.address()));
        }
        let shared = Arc::new(Shared {
            status: Mutex::new(Status::default()),
            facts: Mutex::default(),
            frame: Mutex::new(None),
            frame_no: AtomicU64::new(0),
            want: Mutex::new(initial_want),
            wake: Mutex::new(false),
            wake_cv: Condvar::new(),
            gl_dirty: AtomicBool::new(false),
            live: AtomicBool::new(false),
            shown: AtomicBool::new(true),
            window: Mutex::new(ctx.viewport_id()),
            rule: Mutex::new(rule),
            pass,
            ctx: ctx.clone(),
            quit: AtomicBool::new(false),
            loads: AtomicU64::new(0),
        });

        // Try zero-copy OpenGL render context first when running on Glow.
        let mut gl_state = gl_init.and_then(|init| init_gl_render(fns, handle, init, &shared));
        let mut threads = Vec::new();

        if gl_state.is_none() {
            // Fall back cleanly to `"sw"` software rendering (e.g. wgpu or headless GL failure).
            set_property(fns, handle, c"hwdec", c"auto-copy-safe");
            let api = c("sw");
            let mut params = [
                RenderParam {
                    kind: MPV_RENDER_PARAM_API_TYPE,
                    data: api.as_ptr() as *mut c_void,
                },
                RenderParam {
                    kind: MPV_RENDER_PARAM_INVALID,
                    data: std::ptr::null_mut(),
                },
            ];
            let mut render: Handle = std::ptr::null_mut();
            // SAFETY: the engine runs and has nothing yet that draws. The list ends with the empty
            // entry, and like the name in it, it is only read during the call.
            if unsafe { (fns.render_create)(&mut render, handle, params.as_mut_ptr()) } < 0 {
                // SAFETY: no thread has the handle yet, nothing that draws was made, and it isn't
                // used again.
                unsafe { (fns.terminate)(handle) };
                return Err("The video engine can't draw on this computer.".into());
            }
            let (shared_c, ctx_c, r) = (shared.clone(), ctx.clone(), Ptr(render));
            threads.push(std::thread::spawn(move || {
                render_loop(fns, r.get(), &shared_c, &ctx_c)
            }));
        } else if let Some(gs) = &mut gl_state {
            // Ensure first frame triggers repaint once video starts decoding.
            gs.has_frame = false;
        }

        for (name, format) in [
            ("time-pos", FMT_DOUBLE),
            ("duration", FMT_DOUBLE),
            ("pause", FMT_FLAG),
            ("paused-for-cache", FMT_FLAG),
            ("seeking", FMT_FLAG),
            ("demuxer-cache-time", FMT_DOUBLE),
            ("demuxer-cache-state", FMT_STRING),
            ("eof-reached", FMT_FLAG),
            ("dwidth", FMT_DOUBLE),
            ("dheight", FMT_DOUBLE),
        ] {
            // SAFETY: the engine runs, and mpv copies the name.
            unsafe { (fns.observe)(handle, 0, c(name).as_ptr(), format) };
        }

        {
            let (shared_c, ctx_c, h) = (shared.clone(), ctx.clone(), Ptr(handle));
            threads.push(std::thread::spawn(move || {
                event_loop(fns, h.get(), &shared_c, &ctx_c)
            }));
        }
        let (asks, asked) = channel();
        {
            let (shared_c, h) = (shared.clone(), Ptr(handle));
            threads.push(std::thread::spawn(move || {
                let quit = || shared_c.quit.load(Ordering::SeqCst);
                ask_loop(asked, quit, |ask| pass_on(fns, h.get(), ask));
            }));
        }

        Ok(Self {
            fns,
            handle: Ptr(handle),
            shared,
            asks: Some(asks),
            threads,
            gl_state,
            seen: 0,
            order: Mutex::default(),
        })
    }

    pub fn is_gl(&self) -> bool {
        self.gl_state.is_some()
    }

    /// Gives the texture that pictures are drawn into its name for egui.
    pub fn know_picture(&mut self, frame: &mut eframe::Frame) {
        if let Some(gs) = &mut self.gl_state {
            gs.tex_id
                .get_or_insert_with(|| frame.register_native_glow_texture(gs.tex));
        }
    }

    /// Renders the latest frame directly into the OpenGL FBO texture (zero CPU copy)
    /// and returns `(TextureId, [width, height])` ready for egui painting.
    pub fn render_gl(&mut self) -> Option<(TextureId, [usize; 2])> {
        let gs = self.gl_state.as_mut()?;
        let loaded = self.shared.status.lock().loaded;
        if !loaded {
            gs.has_frame = false;
            return None;
        }
        let tex_id = gs.tex_id?;

        let [w, h] = *self.shared.want.lock();
        let w = w.max(2);
        let h = h.max(2);
        let resized = [w, h] != gs.size;
        let dirty = self.shared.gl_dirty.swap(false, Ordering::AcqRel);
        let first = !gs.has_frame;
        let needs_update = if dirty || resized || first {
            // SAFETY: `render` lives as long as `gs` and can't have left the thread that made it,
            // where OpenGL is current (see `GlInit`).
            let new_frame = unsafe { (self.fns.render_update)(gs.render) & 1 != 0 };
            // Drawn before the video's first picture is there, it would be black.
            new_frame || (resized && !first)
        } else {
            false
        };

        if needs_update {
            // SAFETY: OpenGL is current on this thread, as above, and the texture and the
            // framebuffer are ours until `gs` goes. The list for mpv ends with the empty entry; it
            // and the numbers it points at live until the end of this block, and mpv only needs
            // them during the call. The kinds and types are those in render.h and render_gl.h.
            unsafe {
                if resized {
                    gs.gl.bind_texture(glow::TEXTURE_2D, Some(gs.tex));
                    gs.gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::RGBA8 as i32,
                        w as i32,
                        h as i32,
                        0,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(None),
                    );
                    gs.gl.bind_texture(glow::TEXTURE_2D, None);
                    gs.size = [w, h];
                }
                let mut fbo_param = OpenglFbo {
                    fbo: gs.fbo.0.get() as c_int,
                    w: gs.size[0] as c_int,
                    h: gs.size[1] as c_int,
                    internal_format: glow::RGBA8 as c_int,
                };
                // egui_glow samples FBO textures with v=0 at the top of the screen, which matches
                // libmpv's default (unflipped) FBO orientation; setting FLIP_Y=1 turns it upside down.
                let mut flip_y: c_int = 0;
                let mut block: c_int = 0;
                let mut params = [
                    RenderParam {
                        kind: MPV_RENDER_PARAM_OPENGL_FBO,
                        data: &mut fbo_param as *mut OpenglFbo as *mut c_void,
                    },
                    RenderParam {
                        kind: MPV_RENDER_PARAM_FLIP_Y,
                        data: &mut flip_y as *mut c_int as *mut c_void,
                    },
                    RenderParam {
                        kind: MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                        data: &mut block as *mut c_int as *mut c_void,
                    },
                    RenderParam {
                        kind: MPV_RENDER_PARAM_INVALID,
                        data: std::ptr::null_mut(),
                    },
                ];
                if (self.fns.render)(gs.render, params.as_mut_ptr()) >= 0 {
                    gs.has_frame = true;
                }
                // Restore default framebuffer so egui_glow renders cleanly.
                gs.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            }
        }

        gs.has_frame.then_some((tex_id, gs.size))
    }

    fn run(&self, args: &[&str], wait: bool) {
        self.ask(Ask::Run(args.iter().map(|a| c(a)).collect(), wait));
    }

    fn set(&self, name: &str, value: &str) {
        self.ask(Ask::Set(c(name), c(value)));
    }

    fn ask(&self, ask: Ask) {
        if let Some(asks) = &self.asks {
            asks.send(ask)
                .may_fail("the thread that gets it only ends with the player");
        }
    }

    fn load_inner(
        &self,
        url: &str,
        audio: Option<&str>,
        start: f64,
        audio_only: bool,
        order: Order,
    ) {
        let number = self.begin_anew(Status::default());
        self.set("vid", if audio_only { "no" } else { "auto" });
        self.run(&["change-list", "audio-files", "clr", ""], true);
        if let Some(audio) = audio {
            self.run(&["change-list", "audio-files", "append", audio], true);
        }
        self.set(
            "start",
            &if start > 1.0 {
                format!("{start:.1}")
            } else {
                "none".into()
            },
        );
        // Captions are chosen here; a file's own must not turn up by themselves.
        self.set("sid", "no");
        self.set("pause", "no");
        self.ask(Ask::Load(c(url), number));
        self.now_playing(order);
    }

    /// From here on, what the engine still says about the video before counts for nothing.
    fn begin_anew(&self, status: Status) -> u64 {
        let mut s = self.shared.status.lock();
        *s = status;
        self.shared.facts.lock().clear();
        self.shared.loads.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// What this player was last told to play, to ask how its files are doing.
    pub fn order(&self) -> Order {
        self.order.lock().clone()
    }

    /// Ends what is still waiting for the video before. Only after the engine was told about the
    /// new one, or it would take that for a fault of the new one.
    fn now_playing(&self, order: Order) {
        let before = std::mem::replace(&mut *self.order.lock(), order);
        self.ask(Ask::Ended(before));
    }

    pub fn load(&self, url: &str, audio: Option<&str>, start: f64, audio_only: bool) {
        let refuse = |why: String| {
            self.stop();
            *self.shared.status.lock() = Status {
                error: Some(why),
                refused: true,
                ..Default::default()
            };
        };
        if !crate::api::is_http_url(url) || !audio.is_none_or(crate::api::is_http_url) {
            return refuse("Refused to play an unsupported stream address.".into());
        }
        // Lists of pieces have addresses of their own in them, which the engine follows itself.
        let plain = |u: &str| u.contains("/videoplayback") && !u.contains(".m3u8");
        let by_engine = !(plain(url) && audio.is_none_or(plain));
        let rule = self.shared.rule.lock().clone();
        let mut may = [Some(url), audio]
            .into_iter()
            .flatten()
            .try_for_each(|u| rule.reaches(u));
        if by_engine {
            may = may.and_then(|_| self.shared.pass.as_ref().map_err(String::clone)?.works());
        }
        if let Err(why) = may {
            return refuse(why);
        }
        if let Ok(p) = &self.shared.pass {
            // What was refused before has nothing to do with this one.
            p.refusal();
        }
        let order = Order::default();
        if !by_engine {
            let url = order.name(url, &rule);
            let audio = audio.map(|a| order.name(a, &rule));
            self.load_inner(&url, audio.as_deref(), start, audio_only, order);
        } else {
            self.load_inner(url, audio, start, audio_only, order);
        }
    }

    pub fn load_file(&self, path: &Path, start: f64, audio_only: bool) {
        let Some(path_str) = path.to_str().filter(|_| path.is_file()) else {
            *self.shared.status.lock() = Status {
                error: Some("This file couldn't be opened.".into()),
                ..Default::default()
            };
            return;
        };
        self.load_inner(path_str, None, start, audio_only, Order::default());
    }

    /// A moving picture that the engine draws by itself.
    #[cfg(test)]
    pub fn load_pattern(&self) {
        self.load_raw("av://lavfi:testsrc=size=320x180:rate=30", None, 0.0, false);
    }

    #[cfg(test)]
    fn load_raw(&self, url: &str, audio: Option<&str>, start: f64, audio_only: bool) {
        self.load_inner(url, audio, start, audio_only, Order::default());
    }

    pub fn stop(&self) {
        self.run(&["stop"], false);
        self.now_playing(Order::default());
        self.begin_anew(Status::default());
        *self.shared.frame.lock() = None;
        self.shared.frame_no.fetch_add(1, Ordering::SeqCst);
    }

    /// Has the engine asked for its numbers; `facts` has them a moment later. The engine may need
    /// a while to answer, so the window doesn't wait for it.
    pub fn ask_facts(&self) {
        self.ask(Ask::Facts(self.shared.clone()));
    }

    pub fn facts(&self) -> Facts {
        self.shared.facts.lock().clone()
    }

    pub fn status(&self) -> Status {
        self.shared.status.lock().clone()
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.status.lock().paused = paused;
        self.set("pause", if paused { "yes" } else { "no" });
    }

    pub fn seek(&self, to: f64) {
        {
            let mut s = self.shared.status.lock();
            s.pos = to.clamp(0.0, s.dur.max(0.0));
            s.ended = false;
        }
        self.run(&["seek", &format!("{to:.2}"), "absolute"], false);
    }

    /// Call before `load`. A livestream starts closer to its end, and more of it is kept, so
    /// that pausing and going back work: YouTube itself only offers the last half minute.
    pub fn set_live(&self, live: bool) {
        self.shared.live.store(live, Ordering::SeqCst);
        let from_the_end = format!("{KINDS_OF_ADDRESSES},live_start_index=-2");
        for (name, normal, on_air) in [
            ("demuxer-lavf-o", KINDS_OF_ADDRESSES, &*from_the_end),
            ("demuxer-readahead-secs", "25", "3600"),
            ("demuxer-max-bytes", "48MiB", "96MiB"),
            ("demuxer-max-back-bytes", "16MiB", "64MiB"),
        ] {
            self.set(name, if live { on_air } else { normal });
        }
    }

    pub fn set_volume(&self, volume: f32, muted: bool) {
        self.set("volume", &format!("{:.2}", engine_volume(volume)));
        self.set("mute", if muted { "yes" } else { "no" });
    }

    /// Sets only the mute flag (used by SponsorBlock `mute` segments without overwriting user settings).
    pub fn set_mute_only(&self, muted: bool) {
        self.set("mute", if muted { "yes" } else { "no" });
    }

    pub fn set_volume_max(&self, max: u32) {
        self.set("volume-max", &max.clamp(100, 200).to_string());
    }

    pub fn set_normalize(&self, on: bool) {
        self.set("af", if on { "dynaudnorm" } else { "" });
    }

    /// Everything it fetches from now on goes by this rule, also the rest of what it plays.
    pub fn set_rule(&self, rule: &Rule) {
        *self.shared.rule.lock() = rule.clone();
        if let Ok(p) = &self.shared.pass {
            p.set(rule);
        }
        self.order.lock().follow(rule);
    }

    pub fn set_speed(&self, speed: f32) {
        self.set("speed", &format!("{speed:.2}"));
    }

    /// Space under the subtitles, in the player's 720-line units.
    pub fn set_sub_margin(&self, margin: i32) {
        self.set("sub-margin-y", &margin.clamp(0, 300).to_string());
    }

    pub fn set_loop(&self, on: bool) {
        self.set("loop-file", if on { "inf" } else { "no" });
    }

    pub fn set_subtitle_style(
        &self,
        font_size: u32,
        bg_opacity: u8,
        look: &crate::substyle::SubStyle,
    ) {
        for (k, v) in look.mpv(font_size, bg_opacity) {
            self.set(k, &v);
        }
    }

    pub fn set_caption(&self, track: Option<(&str, &str)>) {
        match track {
            Some((url, title)) => {
                if !crate::api::is_http_url(url) {
                    return;
                }
                self.set("sub-visibility", "yes");
                self.run(&["sub-add", url, "select", title], false);
            }
            None => self.set("sid", "no"),
        }
    }

    pub fn set_caption_file(&self, path: &Path, title: &str) {
        if path.is_file() {
            if let Some(path_str) = path.to_str() {
                self.add_subtitles(path_str, title);
            }
        }
    }

    /// Shows subtitles given as SRT text.
    pub fn set_caption_text(&self, srt: &str, title: &str) {
        self.add_subtitles(&format!("memory://{srt}"), title);
    }

    fn add_subtitles(&self, from: &str, title: &str) {
        // The ones shown until now go, so changing the look doesn't pile up tracks.
        self.run(&["sub-remove"], false);
        self.set("sub-visibility", "yes");
        self.run(&["sub-add", from, "select", title], false);
    }

    /// Steps one frame forward or backward (works best while paused).
    pub fn frame_step(&self, forward: bool) {
        self.run(
            &[if forward {
                "frame-step"
            } else {
                "frame-back-step"
            }],
            false,
        );
    }

    /// Saves the current video frame (with subtitles) to `path`.
    pub fn screenshot_to(&self, path: &Path) -> Result<(), String> {
        make_folder_for(path)?;
        can_write(path)?;
        let s = path.to_string_lossy().to_string();
        self.run(&["screenshot-to-file", &s, "subtitles"], false);
        Ok(())
    }

    /// Whether its picture is on screen. Without one it plays on, but nothing is drawn for it.
    pub fn set_window(&self, id: ViewportId) {
        *self.shared.window.lock() = id;
    }

    pub fn set_shown(&self, on: bool) {
        self.shared.shown.store(on, Ordering::SeqCst);
        if on {
            self.shared.gl_dirty.store(true, Ordering::Release);
            self.shared.poke();
        }
    }

    /// Tells the engine how many pixels the picture covers right now.
    pub fn want_size(&self, w: usize, h: usize) {
        let mut want = self.shared.want.lock();
        if *want != [w, h] && w > 1 && h > 1 {
            *want = [w, h];
            drop(want);
            self.shared.poke();
            self.shared.gl_dirty.store(true, Ordering::Release);
        }
    }

    /// The newest software-rendered picture, when there is one that hasn't been taken yet.
    /// `Some(None)` means the screen was cleared.
    pub fn new_frame(&mut self) -> Option<Option<ColorImage>> {
        if self.gl_state.is_some() {
            return None;
        }
        let no = self.shared.frame_no.load(Ordering::SeqCst);
        if no == self.seen {
            return None;
        }
        self.seen = no;
        Some(self.shared.frame.lock().take())
    }
}

/// Puts a picture from `new_frame` on screen, or takes the last one away.
pub fn show_frame(
    on_screen: &mut Option<TextureHandle>,
    frame: Option<ColorImage>,
    ctx: &Context,
    name: &str,
) {
    match (frame, on_screen) {
        (Some(img), Some(t)) => t.set(img, TextureOptions::LINEAR),
        (Some(img), none) => *none = Some(ctx.load_texture(name, img, TextureOptions::LINEAR)),
        (None, t) => *t = None,
    }
}

/// The engine doesn't say when it can't save a picture, so it is tried before.
fn can_write(path: &Path) -> Result<(), String> {
    let tried = std::fs::File::create(path);
    tried
        .map(drop)
        .map_err(|e| format!("The screenshot couldn't be saved: {e}"))
}

/// Makes the folder a screenshot goes into.
fn make_folder_for(path: &Path) -> Result<(), String> {
    let Some(dir) = path.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Couldn't make the folder for screenshots: {e}"))
}

fn init_gl_render(
    fns: Fns,
    handle: Handle,
    init: &GlInit,
    shared: &Arc<Shared>,
) -> Option<GlState> {
    let mut proc_box = Box::new(init.get_proc_address.clone());
    let mut gl_params = OpenglInitParams {
        get_proc_address: gl_proc_trampoline,
        get_proc_address_ctx: (&mut *proc_box) as *mut GetProcAddress as *mut c_void,
        extra_exts: std::ptr::null(),
    };
    let api = c("opengl");
    let mut params = [
        RenderParam {
            kind: MPV_RENDER_PARAM_API_TYPE,
            data: api.as_ptr() as *mut c_void,
        },
        RenderParam {
            kind: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
            data: &mut gl_params as *mut OpenglInitParams as *mut c_void,
        },
        RenderParam {
            kind: MPV_RENDER_PARAM_INVALID,
            data: std::ptr::null_mut(),
        },
    ];
    let mut render: Handle = std::ptr::null_mut();
    // SAFETY: the engine runs and has nothing yet that draws, and OpenGL is current (see `GlInit`).
    // The list ends with the empty entry and is only read during the call.
    // What `gl_params` leads to is used for longer, so its box goes into `GlState`.
    if unsafe { (fns.render_create)(&mut render, handle, params.as_mut_ptr()) } < 0
        || render.is_null()
    {
        return None;
    }

    let gl = &init.gl;
    // SAFETY: OpenGL is current, as above. Whatever is used was made in this block, and what is
    // taken back in it (`render` too) isn't used again.
    let (fbo, tex) = unsafe {
        let Ok(fbo) = gl.create_framebuffer() else {
            (fns.render_free)(render);
            return None;
        };
        let Ok(tex) = gl.create_texture() else {
            gl.delete_framebuffer(fbo);
            (fns.render_free)(render);
            return None;
        };
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::LINEAR as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::LINEAR as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_S,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_T,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            640,
            360,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(None),
        );
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(tex),
            0,
        );
        let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gl.bind_texture(glow::TEXTURE_2D, None);
        if status != glow::FRAMEBUFFER_COMPLETE {
            gl.delete_texture(tex);
            gl.delete_framebuffer(fbo);
            (fns.render_free)(render);
            return None;
        }
        (fbo, tex)
    };

    // SAFETY: `Player` keeps `shared` until after `drop`, which takes the callback away before
    // anything else goes.
    unsafe {
        (fns.render_callback)(
            render,
            Some(on_gl_render_update),
            Arc::as_ptr(shared) as *mut c_void,
        );
    }

    Some(GlState {
        gl: init.gl.clone(),
        render,
        fbo,
        tex,
        tex_id: None,
        size: [640, 360],
        has_frame: false,
        _proc_box: proc_box,
    })
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.quit.store(true, Ordering::SeqCst);
        self.shared.poke();
        // At once, in case the engine is waiting for a server and so can't answer the others.
        self.order.lock().give_up();
        self.asks = None;
        // SAFETY: the engine runs until the end of this function.
        unsafe { (self.fns.wakeup)(self.handle.0) };
        if let Some(gs) = self.gl_state.take() {
            // SAFETY: it can't have left the thread that made it, where OpenGL is current (see
            // `GlInit`); eframe closes the app before it takes that down. Once the callback is
            // gone, mpv no longer calls it. `render` goes before the engine, as render.h asks, and
            // before its box, which goes with `gs`. None of it is used again.
            unsafe {
                (self.fns.render_callback)(gs.render, None, std::ptr::null_mut());
                (self.fns.render_free)(gs.render);
                gs.gl.delete_framebuffer(gs.fbo);
                // If the texture was never registered with egui_glow, delete it ourselves.
                if gs.tex_id.is_none() {
                    gs.gl.delete_texture(gs.tex);
                }
            }
        }
        for t in self.threads.drain(..) {
            t.join().may_fail("one that crashed has ended as well");
        }
        // SAFETY: the threads that used the handle have ended, whatever drew for it is gone, and
        // nobody can call a player that is being dropped.
        unsafe { (self.fns.terminate)(self.handle.0) };
    }
}

/// How an external player is started.
pub struct Start {
    pub program: String,
    pub args: Vec<String>,
    /// The proxy it was given.
    way: Option<String>,
}

/// Builds the validated program and argument list for launching an external video player.
pub fn build_external_args(
    player_cmd: &str,
    custom_args: &str,
    target: &str,
    title: &str,
    start_pos: f64,
    allow_local_root: Option<&Path>,
    rule: &Rule,
) -> Result<Start, String> {
    let cmd_str = player_cmd.trim();
    if cmd_str.is_empty() {
        return Err("Set an external player command in Settings first.".into());
    }
    let mut parts = split_shell_words(cmd_str);
    if parts.is_empty() {
        return Err("Set an external player command in Settings first.".into());
    }
    if target.is_empty() || target.bytes().any(|b| matches!(b, b'\0' | b'\r' | b'\n')) {
        return Err("Refused to open an unsupported address in the external player.".into());
    }
    let (final_target, is_local_file) =
        if let Some(root) = allow_local_root.filter(|_| Path::new(target).is_absolute()) {
            let Some(canon) = crate::downloads::path_inside(root, Path::new(target)) else {
                return Err("Refused to open a file outside the download folder.".into());
            };
            (canon.to_string_lossy().into_owned(), true)
        } else if crate::api::is_http_url(target) {
            (target.to_string(), false)
        } else {
            return Err("Refused to open an unsupported address in the external player.".into());
        };

    let program = parts.remove(0);
    let mut args = parts;
    args.extend(split_shell_words(custom_args));

    let lower = Path::new(&program)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&program)
        .to_lowercase();
    let (mpv, vlc) = (lower.starts_with("mpv"), lower.starts_with("vlc"));
    let mut way = None;
    if !is_local_file {
        rule.allows(&final_target).map_err(|_| {
            "This video would come from YouTube directly, and Privacy settings say never to do that."
        })?;
        let proxy = crate::net::read_proxy(&rule.proxy)?.is_some();
        if mpv || vlc {
            if proxy || !rule.youtube {
                way = Some(crate::bridge::shared(rule)?);
            }
        } else if proxy {
            return Err("Only mpv and VLC can be told to use your proxy. Another player would go around it.".into());
        }
    }
    if mpv {
        // What comes from a server has to be a video, not a list of other addresses. For a page of
        // YouTube, mpv makes such a list itself.
        if !is_local_file && !crate::net::is_youtube(&final_target) {
            args.extend([
                "--demuxer=lavf".into(),
                "--audio-demuxer=lavf".into(),
                format!("--demuxer-lavf-o={KINDS_OF_ADDRESSES}"),
                "--ytdl=no".into(),
            ]);
        }
        if !title.is_empty() {
            args.push(format!("--force-media-title={title}"));
        }
        if start_pos > 2.0 {
            args.push(format!("--start={start_pos:.0}"));
        }
        if let Some(p) = &way {
            args.push(format!("--http-proxy={p}"));
            args.push(format!("--ytdl-raw-options-append=proxy={p}"));
        }
    } else if vlc {
        if !title.is_empty() {
            args.push(format!("--meta-title={title}"));
        }
        if start_pos > 2.0 {
            args.push(format!("--start-time={start_pos:.0}"));
        }
        if let Some(p) = &way {
            args.push(format!("--http-proxy={p}"));
            // One that is open already would play it without the proxy.
            args.push("--no-one-instance".into());
        }
    }
    args.push("--".to_string());
    args.push(final_target);
    Ok(Start { program, args, way })
}

/// Launches an external video player (`mpv`, `vlc`, or a custom command) in the background.
pub fn launch_external(
    player_cmd: &str,
    custom_args: &str,
    target: &str,
    title: &str,
    start_pos: f64,
    allow_local_root: Option<&Path>,
    rule: &Rule,
) -> Result<(), String> {
    let start = build_external_args(
        player_cmd,
        custom_args,
        target,
        title,
        start_pos,
        allow_local_root,
        rule,
    )?;

    let program = &start.program;
    let mut c = std::process::Command::new(program);
    crate::net::without_exceptions(&mut c);
    if let Some(way) = &start.way {
        // Newer parts of VLC only look here.
        for name in ["http_proxy", "https_proxy", "all_proxy"] {
            c.env(name, way);
        }
    }
    c.args(&start.args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(crate::util::let_go)
        .map_err(|e| format!("Couldn't open {program}: {e}"))
}

pub fn split_shell_words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in s.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The loaded stretches (from, to) in the player's description of its store. After a jump they
/// can overlap; those are one stretch to the viewer.
fn ranges(state: &str) -> Option<Vec<(f64, f64)>> {
    let v: serde_json::Value = serde_json::from_str(state).ok()?;
    let list = v["seekable-ranges"].as_array()?;
    let mut all: Vec<(f64, f64)> = list
        .iter()
        .filter_map(|r| Some((r["start"].as_f64()?, r["end"].as_f64()?)))
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for r in all {
        match out.last_mut() {
            Some(last) if r.0 <= last.1 + 1.0 => last.1 = last.1.max(r.1),
            _ => out.push(r),
        }
    }
    Some(out)
}

fn event_loop(fns: Fns, handle: Handle, shared: &Shared, ctx: &Context) {
    // The number of the video the engine knows about, and of the one it has begun. In between it
    // may still have something to say about the one before.
    let (mut known, mut begun) = (0, 0);
    // The size it told last. It isn't told again if the next video has the same.
    let mut size = (16.0, 9.0);
    while !shared.quit.load(Ordering::SeqCst) {
        // SAFETY: the engine runs until this thread has ended, and only this thread waits for its
        // events. mpv never gives null, and what it gives stays until the next wait, so `ev` and all
        // it leads to are used up in this round. The structs here are the beginning of those in
        // client.h.
        let ev = unsafe { &*(fns.wait_event)(handle, 0.5) };
        let mut repaint = true;
        match ev.id {
            0 => repaint = false,
            1 => break,
            5 if ev.userdata != 0 => known = ev.userdata,
            6 => begun = known,
            7 if !ev.data.is_null() => {
                // SAFETY: it isn't null, and that is what this kind of event brings.
                let end = unsafe { &*(ev.data as *const EventEndFile) };
                let mut s = shared.status.lock();
                if end.reason == 4 && shared.is_newest(begun) {
                    // SAFETY: mpv has a fixed text for every number, also for unknown ones.
                    let msg = unsafe { CStr::from_ptr((fns.error_string)(end.error)) };
                    let why = shared.pass.as_ref().ok().and_then(Pass::refusal);
                    s.refused = why.is_some();
                    s.error = Some(why.unwrap_or_else(|| msg.to_string_lossy().into_owned()));
                }
            }
            8 => {
                let mut s = shared.status.lock();
                if shared.is_newest(begun) {
                    s.loaded = true;
                    (s.width, s.height) = size;
                }
            }
            22 if !ev.data.is_null() => {
                // SAFETY: it isn't null, and that is what this kind of event brings. The name always
                // ends with a zero.
                let (p, name) = unsafe {
                    let p = &*(ev.data as *const EventProperty);
                    (p, CStr::from_ptr(p.name).to_str().unwrap_or(""))
                };
                let has = |format| p.format == format && !p.data.is_null();
                // SAFETY: with this format, client.h says, `data` leads to a double.
                let num = has(FMT_DOUBLE).then(|| unsafe { *(p.data as *const f64) });
                // SAFETY: with this one it leads to an int.
                let flag = has(FMT_FLAG).then(|| unsafe { *(p.data as *const c_int) } != 0);
                let from = (has(FMT_STRING) && shared.live.load(Ordering::SeqCst))
                    // SAFETY: with this one it leads to the address of a text that ends with a zero.
                    .then(|| unsafe { CStr::from_ptr(*(p.data as *const *const c_char)) })
                    .and_then(|t| ranges(&t.to_string_lossy()));
                match name {
                    "dwidth" => size.0 = num.unwrap_or(16.0),
                    "dheight" => size.1 = num.unwrap_or(9.0),
                    _ => {}
                }
                let mut s = shared.status.lock();
                match name {
                    _ if !shared.is_newest(begun) => repaint = false,
                    "demuxer-cache-state" => {
                        repaint = false;
                        if let Some(all) = from {
                            let pos = s.pos;
                            s.cached_from = all
                                .iter()
                                .find(|r| r.0 <= pos && pos <= r.1 + 1.0)
                                .or(all.last())
                                .map(|r| r.0);
                        }
                    }
                    "time-pos" => {
                        if let Some(v) = num {
                            // Repaint a few times a second, not for every tiny step.
                            repaint = (v * 4.0) as i64 != (s.pos * 4.0) as i64;
                            s.pos = v.max(0.0);
                        }
                    }
                    "duration" => s.dur = num.unwrap_or(0.0),
                    "pause" => s.paused = flag.unwrap_or(false),
                    "paused-for-cache" | "seeking" => s.buffering = flag.unwrap_or(false),
                    "demuxer-cache-time" => {
                        s.cached_to = num.unwrap_or(0.0);
                        repaint = false;
                    }
                    "eof-reached" => s.ended = s.loaded && flag.unwrap_or(false),
                    "dwidth" | "dheight" => (s.width, s.height) = size,
                    _ => {}
                }
            }
            _ => {}
        }
        if repaint {
            // The first window also looks after those that can't be seen.
            ctx.request_repaint_of(ViewportId::ROOT);
            ctx.request_repaint_of(*shared.window.lock());
        }
    }
}

/// 64-byte aligned storage, which the engine's fast paths like.
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Block([u8; 64]);

/// Draws in software. `render` belongs to this thread alone, which also lets go of it.
fn render_loop(fns: Fns, render: Handle, shared: &Shared, ctx: &Context) {
    // SAFETY: `shared` stays until this function ends, which takes the callback away again. mpv
    // calls it right away once, so nothing that happened before is missed.
    unsafe {
        let data = shared as *const Shared as *mut c_void;
        (fns.render_callback)(render, Some(on_render_update), data);
    }
    let mut buf: Vec<Block> = Vec::new();
    let mut last = [0usize; 2];
    let mut have_video = false;
    let format = c("rgb0");
    loop {
        {
            let guard = shared.wake.lock();
            let mut woke =
                shared
                    .wake_cv
                    .wait_timeout_while(guard, Duration::from_millis(500), |w| !*w);
            *woke = false;
        }
        if shared.quit.load(Ordering::SeqCst) {
            break;
        }
        // SAFETY: `render` stays until the end of this function, and only this thread uses it.
        let new_picture = unsafe { (fns.render_update)(render) } & 1 != 0;
        have_video |= new_picture;
        if !shared.shown.load(Ordering::SeqCst) {
            // Drawn afresh as soon as it is looked at again.
            last = [0, 0];
            continue;
        }
        let [w, h] = *shared.want.lock();
        if !new_picture && !(have_video && [w, h] != last) {
            if !shared.status.lock().loaded && buf.capacity() > 0 {
                buf = Vec::new();
                last = [0, 0];
                have_video = false;
            }
            continue;
        }
        last = [w, h];
        let blocks_per_row = (w * 4).div_ceil(64);
        let need = blocks_per_row * h + 1;
        buf.resize(need, Block([0; 64]));
        if buf.capacity() > need.saturating_mul(2) && need > 0 {
            buf.truncate(need);
            buf.shrink_to_fit();
        }
        let mut size = [w as c_int, h as c_int];
        let mut stride: usize = blocks_per_row * 64;
        let mut params = [
            RenderParam {
                kind: 17,
                data: size.as_mut_ptr() as *mut c_void,
            },
            RenderParam {
                kind: 18,
                data: format.as_ptr() as *mut c_void,
            },
            RenderParam {
                kind: 19,
                data: &mut stride as *mut usize as *mut c_void,
            },
            RenderParam {
                kind: 20,
                data: buf.as_mut_ptr() as *mut c_void,
            },
            RenderParam {
                kind: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        // SAFETY: `render` as above. The list ends with the empty entry, its kinds and types are those
        // in render.h, and all it leads to lives until after the call. mpv writes `h` rows of
        // `stride` bytes, for which `buf` has room: `stride` is as long as `blocks_per_row` blocks.
        if unsafe { (fns.render)(render, params.as_mut_ptr()) } < 0 {
            continue;
        }
        // SAFETY: `buf` has at least that many bytes, as above, all of them filled by `resize`, and
        // nothing writes to it while `bytes` is in use. Bytes may lie anywhere.
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, stride * h) };
        let mut pixels = Vec::with_capacity(w * h);
        for row in bytes.chunks_exact(stride) {
            pixels.extend(
                row[..w * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| Color32::from_rgb(p[0], p[1], p[2])),
            );
        }
        if shared.status.lock().loaded {
            *shared.frame.lock() = Some(ColorImage::new([w, h], pixels));
            shared.frame_no.fetch_add(1, Ordering::SeqCst);
            draw_once(ctx, *shared.window.lock());
        }
    }
    // SAFETY: `render` as above, and it isn't used again. Without a callback mpv no longer looks at
    // `shared`. `Player` waits for this thread before it ends the engine, as render.h asks.
    unsafe {
        (fns.render_callback)(render, None, std::ptr::null_mut());
        (fns.render_free)(render);
    }
}

#[test]
fn nobody_waits_for_a_busy_engine() {
    let done = Arc::new(Mutex::new(Vec::new()));
    let (asks, asked) = channel();
    let (busy, free) = channel::<()>();
    let there = done.clone();
    let thread = std::thread::spawn(move || {
        ask_loop(
            asked,
            || false,
            |ask| {
                free.recv().may_fail("the end of `busy` is the sign");
                there.lock().push(match ask {
                    Ask::Set(name, _) => name.into_string().unwrap(),
                    Ask::Run(args, _) => args[0].to_string_lossy().into_owned(),
                    Ask::Load(..) => "loadfile".into(),
                    Ask::Ended(_) => "ended".into(),
                    Ask::Facts(_) => "facts".into(),
                });
            },
        )
    });
    asks.send(Ask::Set(c("start"), c("5"))).unwrap();
    asks.send(Ask::Load(c("video"), 1)).unwrap();
    asks.send(Ask::Ended(Order::default())).unwrap();
    assert!(done.lock().is_empty(), "the engine is still busy");
    drop((busy, asks));
    thread.join().unwrap();
    assert_eq!(*done.lock(), ["start", "loadfile", "ended"]);
}

#[test]
fn a_player_that_goes_only_lets_go_of_what_waits() {
    let (asks, asked) = channel();
    asks.send(Ask::Set(c("speed"), c("2"))).unwrap();
    asks.send(Ask::Ended(Order::default())).unwrap();
    drop(asks);
    let mut done = 0;
    ask_loop(
        asked,
        || true,
        |ask| {
            assert!(matches!(ask, Ask::Ended(_)));
            done += 1;
        },
    );
    assert_eq!(done, 1);
}

#[test]
fn a_picture_is_drawn_once() {
    let ctx = Context::default();
    let draw = || {
        ctx.run_ui(Default::default(), |_| ())
            .textures_delta
            .clear()
    };
    while ctx.has_requested_repaint() {
        draw();
    }
    draw_once(&ctx, ViewportId::ROOT);
    assert!(ctx.has_requested_repaint());
    draw();
    assert!(!ctx.has_requested_repaint());
}

#[test]
#[ignore = "Requires libmpv"]
fn renders_video() {
    let mut player = Player::new(&Context::default(), true, None, Path::new("")).unwrap();
    player.want_size(320, 180);
    player.load_raw(
        // A moving test pattern that the engine draws by itself.
        "av://lavfi:testsrc=size=320x180:rate=30",
        None,
        0.,
        false,
    );
    for _ in 0..250 {
        std::thread::sleep(Duration::from_millis(20));
        let state = player.status();
        assert!(state.error.is_none(), "{:?}", state.error);
        if let Some(Some(frame)) = player.new_frame() {
            if state.pos > 0. && frame.pixels().iter().any(|p| p.r() > 100) {
                return;
            }
        }
    }
    panic!("No video frame arrived");
}

#[test]
#[ignore = "Requires libmpv"]
fn a_silent_server_holds_up_neither_the_next_video_nor_the_end() {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/videoplayback", l.local_addr().unwrap());
    std::thread::spawn(move || l.incoming().collect::<Vec<_>>());
    let nap = |ms| std::thread::sleep(Duration::from_millis(ms));

    let p = Player::new(&Context::default(), true, None, Path::new("")).unwrap();
    p.load(&format!("{url}?a"), None, 0.0, false);
    nap(700);
    let began = std::time::Instant::now();
    p.stop();
    p.load_raw("av://lavfi:testsrc=size=320x180:rate=30", None, 0.0, false);
    while !p.status().loaded && began.elapsed().as_secs() < 20 {
        nap(10);
    }
    let next = began.elapsed();
    let error = p.status().error;

    p.load(&format!("{url}?b"), Some(&format!("{url}?c")), 0.0, false);
    nap(700);
    let began = std::time::Instant::now();
    drop(p);
    let end = began.elapsed();
    println!("next video after {next:?}, end after {end:?}, error {error:?}");
    assert!(next.as_secs_f32() < 2.0 && end.as_secs_f32() < 2.0 && error.is_none());
}

/// Somebody goes on to the next video while the last one is just starting.
#[test]
#[ignore = "Requires libmpv"]
fn nothing_of_the_last_video_is_said_of_the_next() {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let silent = format!("http://{}/videoplayback", l.local_addr().unwrap());
    std::thread::spawn(move || l.incoming().collect::<Vec<_>>());
    let p = Player::new(&Context::default(), true, None, Path::new("")).unwrap();
    let video = "av://lavfi:testsrc=size=320x180:rate=30:duration=100";
    let mut wrong = 0;
    for i in 0..150 {
        p.load_raw(video, None, 60.0, false);
        std::thread::sleep(Duration::from_micros(i * 467));
        p.stop();
        p.load(&format!("{silent}?{i}"), None, 0.0, false);
        let mut said = false;
        for _ in 0..100 {
            let s = p.status();
            said |= s.loaded || s.pos > 0.0 || s.dur > 0.0 || s.error.is_some();
            std::thread::sleep(Duration::from_micros(200));
        }
        wrong += u32::from(said);
    }
    assert_eq!(wrong, 0);
    // What is started again has the size it had, though the engine doesn't say so twice.
    for _ in 0..20 {
        p.load_raw(video, None, 0.0, false);
        let began = std::time::Instant::now();
        while !p.status().loaded && began.elapsed().as_secs() < 5 {
            std::thread::sleep(Duration::from_millis(1));
        }
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!((p.status().width, p.status().height), (320.0, 180.0));
    }
}

/// A list names addresses of kinds that know no proxy. The engine must not go there by itself.
#[test]
#[ignore = "Requires libmpv"]
fn a_list_leads_nobody_around_the_proxy() {
    use std::io::{Read, Write};
    let serve = |answer: String| {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap();
        let asked = Arc::new(AtomicU64::new(0));
        let count = asked.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                count.fetch_add(1, Ordering::SeqCst);
                let mut c = c.unwrap();
                let _ = c.read(&mut [0; 4096]);
                let _ = c.write_all(answer.as_bytes());
            }
        });
        (at, asked)
    };
    let (outside, asked) = serve(String::new());
    let mut players = Vec::new();
    // This one makes a reader listen for a broadcast.
    let sdp = "v=0\no=- 0 0 IN IP4 127.0.0.1\ns=x\nc=IN IP4 127.0.0.1\nt=0 0\nm=video 5004 RTP/AVP 96\na=rtpmap:96 H264/90000\n";
    let mut lists = vec![("videoplayback", sdp.to_string())];
    for kind in ["rtsp", "rtmp", "gopher", "mmsh"] {
        let list = format!("{kind}://{outside}/a/b\n");
        lists.push(("list.m3u8", format!("#EXTM3U\n#EXTINF:5,x\n{list}")));
        lists.push(("videoplayback", list));
    }
    for (path, list) in lists {
        for live in [false, true] {
            let (own, got) = serve(format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{list}",
                list.len()
            ));
            for preview in [false, true] {
                let p = if preview {
                    Player::new_preview(&Context::default())
                } else {
                    Player::new(&Context::default(), true, None, Path::new(""))
                };
                let p = p.unwrap();
                p.set_rule(&Rule {
                    proxy: "socks5h://127.0.0.1:9".into(),
                    youtube: false,
                });
                p.set_live(live);
                p.load(&format!("http://{own}/{path}"), None, 0.0, false);
                players.push((p, got.clone()));
            }
        }
    }
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(100));
        let open = std::fs::read_to_string("/proc/self/net/udp").unwrap_or_default();
        assert!(!open.contains(":138C "), "{open}");
    }
    assert!(players
        .iter()
        .all(|(_, got)| got.load(Ordering::SeqCst) > 0));
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}

/// Listens to what the engine really gives out.
#[test]
#[ignore = "Requires libmpv"]
fn half_the_slider_is_half_the_sound() {
    let loudest = |slider: f32| {
        let file = std::env::temp_dir().join(format!("hometube-sound-{}", std::process::id()));
        let options = vec![
            ("config", "no"),
            ("vo", "libmpv"),
            ("idle", "yes"),
            ("volume-max", "200"),
            ("ao", "pcm"),
            ("ao-pcm-waveheader", "no"),
            ("ao-pcm-file", file.to_str().unwrap()),
            ("audio-format", "s16"),
        ];
        let p = Player::new_with_options(&Context::default(), options, None, [640, 360]).unwrap();
        p.set_volume(slider, false);
        p.load_raw("av://lavfi:sine=frequency=440:duration=1", None, 0.0, false);
        std::thread::sleep(Duration::from_millis(1500));
        drop(p);
        let bytes = std::fs::read(&file).unwrap();
        let _ = std::fs::remove_file(&file);
        let samples = bytes.as_chunks::<2>().0.iter();
        samples
            .map(|b| i16::from_le_bytes(*b).unsigned_abs())
            .max()
            .unwrap() as f32
    };
    let full = loudest(1.0);
    let heard = [0.25, 0.5, 0.66, 1.5, 2.0].map(|s| (s, loudest(s) / full));
    println!("{heard:?}");
    assert!(
        heard.iter().all(|(s, got)| (s - got).abs() < 0.02),
        "{heard:?}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loaded_stretches_that_touch_are_one() {
        let got = |t: &str| ranges(t);
        let state = r#"{"seekable-ranges":[{"start":50.0,"end":65.0},{"start":20.0,"end":60.0},{"start":2.0,"end":9.0}]}"#;
        assert_eq!(got(state), Some(vec![(2.0, 9.0), (20.0, 65.0)]));
        assert_eq!(got(r#"{"seekable-ranges":[]}"#), Some(vec![]));
        assert_eq!(got("nonsense"), None);
    }

    #[test]
    fn a_screenshot_without_a_place_to_go_is_not_called_saved() {
        let root = std::env::temp_dir().join(format!("hometube-shot-test-{}", std::process::id()));
        assert_eq!(make_folder_for(&root.join("new").join("a.png")), Ok(()));
        assert!(root.join("new").is_dir());
        // A file is where the folder should be.
        std::fs::write(root.join("file"), b"x").unwrap();
        let said = make_folder_for(&root.join("file").join("a.png"));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(said.is_err());
    }

    #[test]
    fn engines_that_cannot_be_told_how_to_stop_waiting_are_too_old() {
        let version = |major: c_ulong, minor: c_ulong| major << 16 | minor;
        assert!(!new_enough(version(1, 105)));
        assert!(new_enough(version(1, 106)) && new_enough(version(2, 0)));
        // The place in the older ones ends where `cancel` begins.
        assert_eq!(size_of::<crate::stream::Info>(), 6 * size_of::<usize>());
    }

    /// As in the header of mpv 0.32 to 0.34: three pointers, the last one for the extensions.
    #[test]
    fn older_engines_find_every_field_they_read() {
        let one = size_of::<*const c_void>();
        assert_eq!(size_of::<OpenglInitParams>(), 3 * one);
        assert_eq!(
            std::mem::offset_of!(OpenglInitParams, get_proc_address_ctx),
            one
        );
        assert_eq!(std::mem::offset_of!(OpenglInitParams, extra_exts), 2 * one);
    }

    fn by(proxy: &str) -> Rule {
        Rule {
            proxy: proxy.into(),
            youtube: true,
        }
    }

    fn external(
        player: &str,
        custom: &str,
        target: &str,
        title: &str,
        pos: f64,
        root: Option<&Path>,
        proxy: &str,
    ) -> Result<(String, Vec<String>), String> {
        build_external_args(player, custom, target, title, pos, root, &by(proxy))
            .map(|s| (s.program, s.args))
    }

    #[test]
    fn the_volume_slider_is_even() {
        for slider in [0.0, 0.01, 0.25, 0.5, 0.66, 1.0, 1.5, 2.0] {
            let heard = (engine_volume(slider) / 100.0).powi(3);
            assert!((heard - f64::from(slider)).abs() < 1e-6, "{slider} {heard}");
        }
        assert_eq!(engine_volume(1.0), 100.0);
        // Louder than this would be cut off by the engine's limit.
        assert!(engine_volume(2.0) < 200.0);
    }

    #[test]
    fn another_player_follows_no_lists_of_a_server() {
        let own = "http://127.0.0.1:3000/videoplayback?id=x";
        let of = |target| external("mpv", "", target, "", 0.0, None, "").unwrap().1;
        for option in [
            "--demuxer=lavf",
            "--audio-demuxer=lavf",
            "--demuxer-lavf-o=protocol_whitelist=[http,https,tcp,tls,httpproxy,crypto,data]",
            "--ytdl=no",
        ] {
            assert!(of(own).iter().any(|a| a == option), "{option}");
        }
        // It couldn't play these any more.
        let page = of("https://youtu.be/dQw4w9WgXcQ");
        assert!(!page
            .iter()
            .any(|a| a.contains("demuxer") || a.contains("ytdl=")));
    }

    #[test]
    fn build_external_args_validates_target_and_separates_options() {
        let target = "https://youtu.be/dQw4w9WgXcQ";
        let (prog, args) = external("mpv", "--fs", target, "Title", 12.0, None, "").unwrap();
        assert_eq!(prog, "mpv");
        let n = args.len();
        assert!(n >= 2);
        assert_eq!(args[n - 2], "--");
        assert_eq!(args[n - 1], target);

        let root = std::env::temp_dir().join(format!("hometube-mpv-test-{}", std::process::id()));
        let outside = std::env::temp_dir().join(format!("hometube-mpv-out-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&root);
        let inside_file = root.join("video.mp4");
        let _ = std::fs::write(&inside_file, b"ok");
        let _ = std::fs::write(&outside, b"no");

        let (_, local_args) = external(
            "mpv",
            "",
            inside_file.to_str().unwrap(),
            "",
            0.0,
            Some(&root),
            "",
        )
        .unwrap();
        let ln = local_args.len();
        assert_eq!(local_args[ln - 2], "--");
        assert_eq!(
            Path::new(&local_args[ln - 1]),
            std::fs::canonicalize(&inside_file).unwrap()
        );

        assert!(external("mpv", "", "file:///etc/passwd", "", 0.0, None, "").is_err());
        assert!(external("mpv", "", "edl://foo", "", 0.0, None, "").is_err());
        assert!(external("mpv", "", "--script=/tmp/evil.lua", "", 0.0, None, "").is_err());
        assert!(external(
            "mpv",
            "",
            outside.to_str().unwrap(),
            "",
            0.0,
            Some(&root),
            "",
        )
        .is_err());
        assert!(external("\"\"", "", target, "", 0.0, None, "").is_err());

        let _ = std::fs::remove_file(&inside_file);
        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir(&root);
    }

    #[test]
    fn other_players_only_get_a_way_that_keeps_to_the_proxy() {
        let url = "https://youtu.be/dQw4w9WgXcQ";
        for proxy in [
            "http://10.0.0.1:8080",
            "socks5://10.0.0.1:9050",
            "10.0.0.1:80",
        ] {
            for player in ["mpv", "vlc", "/usr/bin/vlc"] {
                let (_, args) = external(player, "", url, "", 0.0, None, proxy).unwrap();
                // The bridge, as neither knows every kind; and nobody can read the real one here.
                let way = args
                    .iter()
                    .find_map(|a| a.strip_prefix("--http-proxy="))
                    .unwrap();
                assert!(way.contains("@127.0.0.1:"), "{way}");
                assert!(!args.iter().any(|a| a.contains("10.0.0.1")));
                if player == "mpv" {
                    assert!(args.contains(&format!("--ytdl-raw-options-append=proxy={way}")));
                }
            }
            assert!(external("celluloid", "", url, "", 0.0, None, proxy).is_err());
        }
        for proxy in ["https://10.0.0.1:8080", "nonsense://x"] {
            for player in ["mpv", "vlc", "celluloid"] {
                assert!(
                    external(player, "", url, "", 0.0, None, proxy).is_err(),
                    "{proxy}"
                );
            }
        }
        for player in ["mpv", "vlc", "celluloid"] {
            let (_, args) = external(player, "", url, "", 0.0, None, "").unwrap();
            assert_eq!(args, ["--", url]);
        }
    }

    #[test]
    fn other_players_stay_away_from_youtube_when_that_is_switched_off() {
        let open = |player: &str, url: &str| {
            build_external_args(player, "", url, "", 0.0, None, &Rule::default())
        };
        for player in ["mpv", "vlc", "celluloid"] {
            assert!(open(player, "https://youtu.be/dQw4w9WgXcQ").is_err());
            assert!(open(player, "http://127.0.0.1:3000/latest_version?id=x").is_ok());
        }
    }

    #[test]
    fn a_file_of_the_person_needs_no_proxy() {
        let root =
            std::env::temp_dir().join(format!("hometube-own-file-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&root);
        let file = root.join("local.mp4");
        std::fs::write(&file, b"ok").unwrap();
        for player in ["mpv", "vlc", "celluloid"] {
            let path = file.to_str().unwrap();
            let (_, args) = external(
                player,
                "",
                path,
                "",
                0.0,
                Some(&root),
                "http://127.0.0.1:8080",
            )
            .unwrap();
            assert!(!args.iter().any(|a| a.contains("proxy")), "{args:?}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_that_cannot_be_written_to_is_said() {
        let dir = std::env::temp_dir().join(format!("hometube-shot-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("taken.png")).unwrap();
        assert!(can_write(&dir.join("new.png")).is_ok());
        let e = can_write(&dir.join("taken.png")).unwrap_err();
        assert!(e.starts_with("The screenshot couldn't be saved"), "{e}");
        assert!(can_write(&dir.join("missing/new.png")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
