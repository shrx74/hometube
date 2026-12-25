//! The small icon in the desktop's tray. With "Close to tray" on, closing the window leaves HomeTube
//! at work behind that icon, and the window comes back from there. Only on Linux so far.
//!
//! The window is really closed then, because Wayland has no way to hide one. What it needed goes with
//! it: players, pictures and the graphics card. The library, downloads and the bell stay, and go on in
//! `rest` until a window is wanted again.

use crate::lock::Root;
use crate::util::MayFail;
use eframe::egui::{self, RawInput};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
pub use icon::Tray;
#[cfg(not(target_os = "linux"))]
pub use nothing::Tray;

/// Whether this system has a tray that HomeTube knows how to use.
pub const KNOWN: bool = cfg!(target_os = "linux");

/// What the person chose at the icon.
#[cfg_attr(
    not(target_os = "linux"),
    expect(dead_code, reason = "there is no icon to choose at")
)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Wish {
    Open,
    Quit,
}

/// The program, which outlives its window. Empty until the first one is there.
#[derive(Clone, Default)]
pub struct Slot(Rc<RefCell<Option<Rc<RefCell<Root>>>>>);

impl Slot {
    /// For a window that has just been made: what it shows is new, or comes back from the tray.
    pub fn fill(
        &self,
        cc: &eframe::CreationContext<'_>,
        new: impl FnOnce() -> Root,
    ) -> Rc<RefCell<Root>> {
        let mut slot = self.0.borrow_mut();
        if let Some(root) = &*slot {
            root.borrow_mut().come_back(cc);
            return root.clone();
        }
        slot.insert(Rc::new(RefCell::new(new()))).clone()
    }

    /// After the window is closed. Waits as long as HomeTube stays in the tray, and gives back what
    /// the next window needs; nothing when it was meant to end.
    pub fn rest(&self) -> Option<egui::Context> {
        let root = self.0.borrow().clone()?;
        let ctx = root.borrow().resting()?;
        rest(&root, &ctx).then_some(ctx)
    }

    /// The window couldn't be opened again: saves everything before the program ends.
    pub fn give_up(&self) {
        if let Some(root) = self.0.borrow().as_ref() {
            root.borrow_mut().finish();
        }
    }
}

/// Without a window nothing is urgent.
const AT_MOST_EVERY: Duration = Duration::from_millis(100);
/// Nobody asked for anything, but a clock may have to be looked at.
const AT_LEAST_EVERY: Duration = Duration::from_secs(30);

/// Does what goes on without a window. True when one is wanted again, false when all should end.
fn rest(root: &RefCell<Root>, ctx: &egui::Context) -> bool {
    let (tx, asked) = channel();
    ctx.set_request_repaint_callback(move |i| {
        tx.send(Instant::now() + i.delay)
            .may_fail("a window is there again, and has a way of its own");
    });
    let mut last = Instant::now();
    let mut due = last;
    loop {
        match asked.recv_timeout(due.saturating_duration_since(Instant::now())) {
            Ok(at) => {
                due = due.min(at.max(last + AT_MOST_EVERY));
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return true,
        }
        last = Instant::now();
        due = last + AT_LEAST_EVERY;
        let mut root = root.borrow_mut();
        let unseen = RawInput {
            focused: false,
            ..Default::default()
        };
        // What it would tell a window has nowhere to go.
        drop(ctx.run_logic(&unseen, |ctx| root.logic_unseen(ctx)));
        if root.quitting() {
            root.finish();
            return false;
        }
        if root.wants_window() {
            return true;
        }
    }
}

#[cfg(target_os = "linux")]
mod icon {
    use super::Wish;
    use crate::locks::Mutex;
    use ksni::blocking::{Handle, TrayMethods};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::Arc;

    type Wake = Arc<dyn Fn() + Send + Sync>;

    struct Icon {
        wishes: Sender<Wish>,
        there: Arc<AtomicBool>,
        wake: Wake,
    }

    impl Icon {
        fn wish(&self, what: Wish) {
            if self.wishes.send(what).is_ok() {
                (self.wake)();
            }
        }

        fn set_there(&self, there: bool) {
            self.there.store(there, Ordering::SeqCst);
            (self.wake)();
        }
    }

    impl ksni::Tray for Icon {
        fn id(&self) -> String {
            "hometube".into()
        }

        fn title(&self) -> String {
            crate::NAME.into()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let i = crate::icon();
            let (dots, _) = i.rgba.as_chunks::<4>();
            let argb = dots.iter().flat_map(|[r, g, b, a]| [*a, *r, *g, *b]);
            vec![ksni::Icon {
                width: i.width as i32,
                height: i.height as i32,
                data: argb.collect(),
            }]
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            self.wish(Wish::Open);
        }

        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            let item = |label: &str, what: Wish| {
                ksni::menu::StandardItem {
                    label: label.into(),
                    activate: Box::new(move |icon: &mut Self| icon.wish(what)),
                    ..Default::default()
                }
                .into()
            };
            vec![
                item("Open HomeTube", Wish::Open),
                ksni::MenuItem::Separator,
                item("Quit", Wish::Quit),
            ]
        }

        fn watcher_online(&self) {
            self.set_there(true);
        }

        fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
            self.set_there(false);
            true
        }
    }

    /// Gone from the tray when this is dropped.
    pub struct Tray {
        wishes: Receiver<Wish>,
        there: Arc<AtomicBool>,
        shown: Arc<Mutex<Shown>>,
    }

    enum Shown {
        /// The desktop is being asked.
        Soon,
        Icon(Handle<Icon>),
        /// The desktop has no such thing, or the icon isn't wanted any more.
        Never,
    }

    impl Tray {
        /// Asking the desktop can take a moment, so that isn't waited for.
        pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
            let (tx, wishes) = channel();
            let there = Arc::new(AtomicBool::new(true));
            let shown = Arc::new(Mutex::new(Shown::Soon));
            let wake: Wake = Arc::new(wake);
            let icon = Icon {
                wishes: tx,
                there: there.clone(),
                wake: wake.clone(),
            };
            let mine = shown.clone();
            std::thread::spawn(move || {
                // The desktop's panel may start later than HomeTube, or once more.
                let handle = icon.assume_sni_available(true).spawn();
                let mut shown = mine.lock();
                *shown = match (handle, &*shown) {
                    (Ok(h), Shown::Soon) => Shown::Icon(h),
                    (Ok(h), _) => {
                        h.shutdown();
                        Shown::Never
                    }
                    (Err(_), _) => Shown::Never,
                };
                drop(shown);
                wake();
            });
            Self {
                wishes,
                there,
                shown,
            }
        }

        /// Whether the icon can be seen, so that the window may go.
        pub fn is_there(&self) -> bool {
            matches!(&*self.shown.lock(), Shown::Icon(h) if !h.is_closed())
                && self.there.load(Ordering::SeqCst)
        }

        /// Nothing can be said yet.
        pub fn is_starting(&self) -> bool {
            matches!(&*self.shown.lock(), Shown::Soon)
        }

        pub fn wish(&self) -> Option<Wish> {
            self.wishes.try_recv().ok()
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            if let Shown::Icon(h) = std::mem::replace(&mut *self.shown.lock(), Shown::Never) {
                h.shutdown();
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod nothing {
    use super::Wish;

    pub struct Tray;

    impl Tray {
        pub fn new(_: impl Fn() + Send + Sync + 'static) -> Self {
            Self
        }

        pub fn is_there(&self) -> bool {
            false
        }

        pub fn is_starting(&self) -> bool {
            false
        }

        pub fn wish(&self) -> Option<Wish> {
            None
        }
    }
}
