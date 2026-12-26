//! Views that macOS draws on top of the window: its video player, and a web view
//! for documents that Quick Look turned into a page. GPUI only knows where they are.
//!
//! They cover whatever GPUI draws below them, so a view that was not painted in a
//! frame, or that an overlay needs the room of, is hidden at the end of the frame.
use super::documents::{self, Web};
use block2::Block;
use gpui::{canvas, prelude::*, Bounds, Canvas, Pixels, Window};
use objc2::{
    ffi::NSInteger,
    msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel},
    sel, MainThreadMarker,
};
use objc2_app_kit::NSView;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString, NSURL};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{Arc, OnceLock},
};

#[link(name = "AVKit", kind = "framework")]
extern "C" {}
#[link(name = "AVFoundation", kind = "framework")]
extern "C" {}
#[link(name = "WebKit", kind = "framework")]
extern "C" {}

/// What to show in a view.
#[derive(Clone)]
pub(super) enum Show {
    /// A video or a sound.
    Movie(PathBuf),
    Page(Arc<Web>),
}

impl Show {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Movie(a), Self::Movie(b)) => a == b,
            (Self::Page(a), Self::Page(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

struct Shown {
    show: Show,
    view: Retained<NSView>,
    player: Option<Retained<AnyObject>>,
    /// The web view does not keep it.
    _guard: Option<Retained<AnyObject>>,
    painted: bool,
}

impl Shown {
    fn pause(&self) {
        if let Some(player) = &self.player {
            // SAFETY: An AVPlayer, on the main thread.
            unsafe { msg_send![&**player, pause] }
        }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.pause();
        if self.player.is_some() {
            // SAFETY: An AVPlayerView. Without a player it lets go of the file.
            unsafe { msg_send![&*self.view, setPlayer: std::ptr::null::<AnyObject>()] }
        }
        self.view.removeFromSuperview();
    }
}

type Place = RefCell<Option<Shown>>;

thread_local! {
    static PLACES: RefCell<Vec<Weak<Place>>> = const { RefCell::new(Vec::new()) };
}

/// The place for one view. The view goes away with it.
pub(super) struct Slot(Rc<Place>);

impl Default for Slot {
    fn default() -> Self {
        let place = Rc::new(Place::default());
        PLACES.with_borrow_mut(|places| {
            places.retain(|place| place.strong_count() > 0);
            places.push(Rc::downgrade(&place));
        });
        Self(place)
    }
}

impl Slot {
    pub(super) fn clear(&self) {
        self.0.take();
    }

    /// An element that keeps the view where it is painted.
    pub(super) fn element(&self, show: Show) -> Canvas<()> {
        let place = self.0.clone();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| put(&place, &show, bounds, window),
        )
        .size_full()
    }
}

/// Before a frame is painted.
pub(super) fn begin() {
    each(|shown| shown.painted = false);
}

/// After it. `covered` hides every view while something else needs the room.
pub(super) fn end(covered: bool) {
    each(|shown| {
        if !shown.painted {
            shown.pause();
        }
        let hide = covered || !shown.painted;
        if shown.view.isHidden() != hide {
            shown.view.setHidden(hide);
        }
    });
}

fn each(mut change: impl FnMut(&mut Shown)) {
    PLACES.with_borrow(|places| {
        for place in places.iter().filter_map(Weak::upgrade) {
            if let Some(shown) = place.borrow_mut().as_mut() {
                change(shown);
            }
        }
    });
}

/// The view of the window. Tests have none.
fn window_view(window: &Window) -> Option<Retained<NSView>> {
    if cfg!(test) {
        return None;
    }
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    // SAFETY: GPUI returns its own NSView, which lives as long as the window.
    unsafe { Retained::retain(handle.ns_view.as_ptr().cast()) }
}

fn put(place: &Place, show: &Show, bounds: Bounds<Pixels>, window: &Window) {
    let (Some(parent), Some(mtm)) = (window_view(window), MainThreadMarker::new()) else {
        return;
    };
    let mut place = place.borrow_mut();
    if !place.as_ref().is_some_and(|shown| shown.show.same(show)) {
        // The old one leaves first.
        place.take();
        *place = make(show, mtm);
        if let Some(shown) = &*place {
            parent.addSubview(&shown.view);
        }
    }
    let Some(shown) = place.as_mut() else {
        return;
    };
    let (x, y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    // AppKit counts from the bottom, unless a view says otherwise.
    let y = match parent.isFlipped() {
        true => f64::from(y),
        false => parent.bounds().size.height - f64::from(y + height),
    };
    let frame = NSRect::new(
        NSPoint::new(x.into(), y),
        NSSize::new(width.max(1.).into(), height.max(1.).into()),
    );
    if shown.view.frame() != frame {
        shown.view.setFrame(frame);
        if let Show::Page(page) = &shown.show {
            // Slides and paper are as wide as the pane.
            let zoom = (f64::from(width) / page.width).clamp(0.2, 2.);
            // SAFETY: A WKWebView.
            unsafe { msg_send![&*shown.view, setPageZoom: zoom] }
        }
    }
    shown.painted = true;
}

extern "C-unwind" fn no(_: &AnyObject, _: Sel) -> Bool {
    Bool::NO
}

/// The same view, but the list keeps the keys when somebody clicks in it.
fn without_keys(name: &std::ffi::CStr, parent: &std::ffi::CStr) -> Option<&'static AnyClass> {
    if let Some(class) = AnyClass::get(name) {
        return Some(class);
    }
    let mut class = ClassBuilder::new(name, AnyClass::get(parent)?)?;
    // SAFETY: The method has no arguments and returns a BOOL.
    unsafe {
        class.add_method(
            sel!(acceptsFirstResponder),
            no as extern "C-unwind" fn(_, _) -> _,
        );
    }
    Some(class.register())
}

/// Only the document itself may load. A click on a link does nothing, because a
/// preview must never reach the network.
extern "C-unwind" fn decide(
    _: &AnyObject,
    _: Sel,
    _web: &AnyObject,
    action: &AnyObject,
    answer: &Block<dyn Fn(NSInteger)>,
) {
    /// Not a link, a form or anything else that somebody clicked.
    const OTHER: NSInteger = -1;
    // SAFETY: A WKNavigationAction and its NSURLRequest.
    let allowed = unsafe {
        let kind: NSInteger = msg_send![action, navigationType];
        let request: Retained<AnyObject> = msg_send![action, request];
        let url: Option<Retained<NSURL>> = msg_send![&*request, URL];
        // The only page that Ferrum writes. Pictures in it are not navigation.
        let page = |url: Retained<NSURL>| {
            let name = url.lastPathComponent();
            url.isFileURL() && name.is_some_and(|name| name.to_string() == documents::PAGE)
        };
        kind == OTHER && url.is_some_and(page)
    };
    answer.call((NSInteger::from(allowed),));
}

fn guard() -> Option<&'static AnyClass> {
    static CLASS: OnceLock<Option<&'static AnyClass>> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let mut class = ClassBuilder::new(c"FerrumPageGuard", AnyClass::get(c"NSObject")?)?;
        // SAFETY: The types are those of WKNavigationDelegate.
        unsafe {
            class.add_method(
                sel!(webView:decidePolicyForNavigationAction:decisionHandler:),
                decide as extern "C-unwind" fn(_, _, _, _, _),
            );
        }
        Some(class.register())
    })
}

fn url(path: &Path) -> Option<Retained<NSURL>> {
    Some(NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?)))
}

fn make(show: &Show, _: MainThreadMarker) -> Option<Shown> {
    let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(1., 1.));
    // SAFETY: Every selector belongs to its class and gets the types that Apple
    // documents. All of it runs on the main thread.
    unsafe {
        match show {
            Show::Movie(path) => {
                let class = without_keys(c"FerrumPlayerView", c"AVPlayerView")?;
                let url = url(path)?;
                let player: Retained<AnyObject> =
                    msg_send![AnyClass::get(c"AVPlayer")?, playerWithURL: &*url];
                let view: Retained<NSView> = {
                    let new: objc2::rc::Allocated<NSView> = msg_send![class, alloc];
                    msg_send![new, initWithFrame: frame]
                };
                /// AVPlayerViewControlsStyleInline.
                const INLINE: NSInteger = 1;
                let _: () = msg_send![&*view, setControlsStyle: INLINE];
                let _: () = msg_send![&*view, setShowsFullScreenToggleButton: Bool::YES];
                let _: () = msg_send![&*view, setPlayer: &*player];
                Some(Shown {
                    show: show.clone(),
                    view,
                    player: Some(player),
                    _guard: None,
                    painted: true,
                })
            }
            Show::Page(page) => {
                let class = without_keys(c"FerrumPageView", c"WKWebView")?;
                let settings: Retained<AnyObject> =
                    msg_send![AnyClass::get(c"WKWebViewConfiguration")?, new];
                let pages: Retained<AnyObject> = msg_send![&*settings, defaultWebpagePreferences];
                let _: () = msg_send![&*pages, setAllowsContentJavaScript: Bool::NO];
                let store: Retained<AnyObject> = msg_send![
                    AnyClass::get(c"WKWebsiteDataStore")?,
                    nonPersistentDataStore
                ];
                let _: () = msg_send![&*settings, setWebsiteDataStore: &*store];
                let view: Retained<NSView> = {
                    let new: objc2::rc::Allocated<NSView> = msg_send![class, alloc];
                    msg_send![new, initWithFrame: frame, configuration: &*settings]
                };
                let guard: Retained<AnyObject> = msg_send![guard()?, new];
                let _: () = msg_send![&*view, setNavigationDelegate: &*guard];
                let (file, folder) = (url(&page.file)?, url(page.file.parent()?)?);
                let _: Option<Retained<AnyObject>> =
                    msg_send![&*view, loadFileURL: &*file, allowingReadAccessToURL: &*folder];
                Some(Shown {
                    show: show.clone(),
                    view,
                    player: None,
                    _guard: Some(guard),
                    painted: true,
                })
            }
        }
    }
}
