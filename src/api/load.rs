//! Slow work away from the thread that draws: one answer, one that a page waits for, and lists
//! that grow.

use super::types::Item;
use crate::locks::Mutex;
use eframe::egui::Context;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Cooperative cancellation token shared between the UI and an in-flight background worker.
#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Something being fetched on another thread; cancelled automatically on drop.
pub struct Fetch<T> {
    slot: Arc<Mutex<Option<Result<T, String>>>>,
    cancel: CancelToken,
}

impl<T: Send + 'static> Fetch<T> {
    pub fn run(ctx: &Context, work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        Self::run_cancellable(ctx, move |_| work())
    }

    pub fn run_cancellable(
        ctx: &Context,
        work: impl FnOnce(CancelToken) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let slot = Arc::new(Mutex::new(None));
        let cancel = CancelToken::new();
        let (out, ctx, tok) = (slot.clone(), ctx.clone(), cancel.clone());
        std::thread::spawn(move || {
            // Without an answer the page would wait forever.
            let work = std::panic::AssertUnwindSafe(|| work(tok.clone()));
            let result = std::panic::catch_unwind(work)
                .unwrap_or_else(|_| Err("Something went wrong while loading this.".into()));
            if !tok.is_cancelled() {
                *out.lock() = Some(result);
                crate::windows::wake(&ctx);
            }
        });
        Self { slot, cancel }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn take(&self) -> Option<Result<T, String>> {
        if self.cancel.is_cancelled() {
            return None;
        }
        self.slot.lock().take()
    }
}

impl<T> Drop for Fetch<T> {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[derive(Default)]
pub enum Load<T> {
    #[default]
    Idle,
    Busy(Fetch<T>),
    Ready(T),
    Failed(String),
}

impl<T: Send + 'static> Load<T> {
    pub fn start(ctx: &Context, work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        Load::Busy(Fetch::run(ctx, work))
    }

    pub fn start_cancellable(
        ctx: &Context,
        work: impl FnOnce(CancelToken) -> Result<T, String> + Send + 'static,
    ) -> Self {
        Load::Busy(Fetch::run_cancellable(ctx, work))
    }

    /// True when the result arrived just now.
    pub fn poll(&mut self) -> bool {
        if let Load::Busy(f) = self {
            if let Some(result) = f.take() {
                *self = match result {
                    Ok(v) => Load::Ready(v),
                    Err(e) => Load::Failed(e),
                };
                return true;
            }
        }
        false
    }

    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(v) => Some(v),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Cursor {
    Page(u32),
    Token(String),
}

impl Cursor {
    /// For lists whose parts have numbers. One that goes on by a word begins at the front.
    pub fn number(&self) -> u32 {
        match self {
            Cursor::Page(n) => *n,
            Cursor::Token(_) => 1,
        }
    }
}

pub type FeedPage = (Vec<Item>, Option<Cursor>);
type Source = Arc<dyn Fn(Cursor, CancelToken) -> Result<FeedPage, String> + Send + Sync>;

/// A list that grows while the person scrolls.
pub struct Feed {
    pub items: Vec<Item>,
    pub error: Option<String>,
    seen: HashSet<String>,
    source: Source,
    busy: Option<Fetch<FeedPage>>,
    next: Option<Cursor>,
    dry: u32,
}

impl Feed {
    pub fn new(
        source: impl Fn(Cursor) -> Result<FeedPage, String> + Send + Sync + 'static,
    ) -> Self {
        Self::new_cancellable(move |c, _| source(c))
    }

    pub fn new_cancellable(
        source: impl Fn(Cursor, CancelToken) -> Result<FeedPage, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            items: Vec::new(),
            error: None,
            seen: HashSet::new(),
            source: Arc::new(source),
            busy: None,
            next: Some(Cursor::Page(1)),
            dry: 0,
        }
    }

    pub fn loading(&self) -> bool {
        self.busy.is_some()
    }

    pub fn finished(&self) -> bool {
        self.next.is_none() && self.busy.is_none()
    }

    pub fn cancel(&mut self) {
        if let Some(b) = self.busy.take() {
            b.cancel();
        }
    }

    pub fn poll(&mut self) {
        let Some(result) = self.busy.as_ref().and_then(|b| b.take()) else {
            return;
        };
        self.busy = None;
        match result {
            Ok((items, next)) => {
                let before = self.items.len();
                for item in items {
                    if self.seen.insert(item.key()) {
                        self.items.push(item);
                    }
                }
                // Pages with nothing new mean the end, whatever the server says. One alone may
                // only have held things the person has blocked.
                self.dry = if self.items.len() == before {
                    self.dry + 1
                } else {
                    0
                };
                self.next = next.filter(|_| self.dry < 3);
            }
            Err(e) => self.error = Some(e),
        }
    }

    pub fn more(&mut self, ctx: &Context) {
        if self.busy.is_some() || self.error.is_some() {
            return;
        }
        if let Some(cursor) = self.next.clone() {
            let source = self.source.clone();
            self.busy = Some(Fetch::run_cancellable(ctx, move |cancel| {
                source(cursor, cancel)
            }));
        }
    }

    pub fn retry(&mut self, ctx: &Context) {
        self.error = None;
        self.more(ctx);
    }
}
