use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send,
    rc::Retained,
    runtime::{AnyClass, ProtocolObject},
};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSObject, NSObjectProtocol, NSRunLoop, NSRunLoopCommonModes, NSTimer};
use objc2_quartz_core::{
    CAMetalDisplayLink, CAMetalDisplayLinkDelegate, CAMetalDisplayLinkUpdate, CAMetalDrawable as _,
    CAMetalLayer,
};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use crate::fast::resting_surfaces::{Quiet, RestingSurfaces};

struct MetalDisplayLinkDelegateIvars {
    callback: Box<dyn Fn(&CAMetalDisplayLinkUpdate)>,
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = MetalDisplayLinkDelegateIvars]
    struct MetalDisplayLinkDelegate;

    unsafe impl NSObjectProtocol for MetalDisplayLinkDelegate {}

    unsafe impl CAMetalDisplayLinkDelegate for MetalDisplayLinkDelegate {
        #[unsafe(method(metalDisplayLink:needsUpdate:))]
        fn needs_update(&self, _link: &CAMetalDisplayLink, update: &CAMetalDisplayLinkUpdate) {
            // The callback may destroy its frame source, releasing our owner's retain.
            let delegate = self.retain();
            (delegate.ivars().callback)(update);
        }
    }
);

impl MetalDisplayLinkDelegate {
    fn new(
        main_thread: MainThreadMarker,
        callback: impl Fn(&CAMetalDisplayLinkUpdate) + 'static,
    ) -> Retained<Self> {
        let this = Self::alloc(main_thread).set_ivars(MetalDisplayLinkDelegateIvars {
            callback: Box::new(callback),
        });
        // SAFETY: `NSObject`'s `init` is its designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

/// Gives the layer's surfaces back while no frames are drawn: see
/// [`crate::fast::resting_surfaces`].
struct Surfaces {
    layer: Retained<CAMetalLayer>,
    link: Retained<CAMetalDisplayLink>,
    resting: RefCell<RestingSurfaces>,
    looking_later: Cell<bool>,
}

impl Surfaces {
    fn handed_out(&self, update: &CAMetalDisplayLinkUpdate) {
        let surface = Retained::as_ptr(&update.drawable().texture()) as *const () as usize;
        self.resting.borrow_mut().update(Instant::now(), surface);
    }

    fn look(self: &Rc<Self>) {
        // A frame is being asked for or drawn: its surface isn't ours to free.
        if !self.link.isPaused() {
            self.look_after(Duration::from_millis(250));
            return;
        }
        let quiet = self.resting.borrow().quiet(Instant::now());
        match quiet {
            Quiet::GiveBack => {
                // The layer frees its surfaces when their size changes. The
                // one on screen stays until another takes its place.
                let size = self.layer.drawableSize();
                self.layer
                    .setDrawableSize(CGSize::new(size.width, size.height + 1.));
                self.layer.setDrawableSize(size);
                self.resting.borrow_mut().given_back();
            }
            Quiet::Wait(left) => self.look_after(left),
            Quiet::Done => {}
        }
    }

    fn look_after(self: &Rc<Self>, delay: Duration) {
        if self.looking_later.replace(true) {
            return;
        }
        let this: Weak<Self> = Rc::downgrade(self);
        let block = block2::RcBlock::new(move |_| {
            if let Some(this) = this.upgrade() {
                this.looking_later.set(false);
                this.look();
            }
        });
        // SAFETY: links live on the main thread, whose run loop runs the timer
        // there too, so the block never leaves it.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(delay.as_secs_f64(), false, &block)
        };
        timer.setTolerance(0.1);
    }
}

/// A main-run-loop source of Metal drawables on macOS 14+ and iOS/iPadOS 17+.
///
/// Callbacks run on the run loop the link is registered with:
/// <https://developer.apple.com/documentation/quartzcore/cametaldisplaylink>.
/// This wrapper uses the main run loop because GPUI renders on the foreground thread.
pub struct MetalFrameSource {
    link: Retained<CAMetalDisplayLink>,
    surfaces: Rc<Surfaces>,
    // The link holds its delegate weakly.
    _delegate: Retained<MetalDisplayLinkDelegate>,
    _main_thread: MainThreadMarker,
}

impl MetalFrameSource {
    /// Whether this system has `CAMetalDisplayLink` (macOS 14+, iOS/iPadOS 17+).
    pub fn is_available() -> bool {
        AnyClass::get(c"CAMetalDisplayLink").is_some()
    }

    /// Starts delivering updates for `layer`, or returns `None` where
    /// `CAMetalDisplayLink` is unavailable.
    pub fn new(
        layer: &CAMetalLayer,
        main_thread: MainThreadMarker,
        callback: impl Fn(&CAMetalDisplayLinkUpdate) + 'static,
    ) -> Option<Self> {
        if !Self::is_available() {
            return None;
        }
        let link = CAMetalDisplayLink::initWithMetalLayer(CAMetalDisplayLink::alloc(), layer);
        let surfaces = Rc::new(Surfaces {
            layer: layer.retain(),
            link: link.clone(),
            resting: RefCell::new(RestingSurfaces::new(Instant::now())),
            looking_later: Cell::new(false),
        });
        let delegate = MetalDisplayLinkDelegate::new(main_thread, {
            let surfaces = surfaces.clone();
            move |update| {
                surfaces.handed_out(update);
                callback(update);
            }
        });
        link.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // The default range follows the display and system power policy:
        // https://developer.apple.com/documentation/quartzcore/cametaldisplaylink/preferredframeraterange
        // SAFETY: the retained marker confines the source to the main thread,
        // and the main run loop outlives the source.
        unsafe { link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
        Some(Self {
            link,
            surfaces,
            _delegate: delegate,
            _main_thread: main_thread,
        })
    }

    /// A paused link delivers no updates and acquires no drawables.
    pub fn set_paused(&self, paused: bool) {
        if self.link.isPaused() == paused {
            return;
        }
        self.link.setPaused(paused);
        if paused {
            self.surfaces.look_after(Duration::from_secs(1));
        } else {
            self.surfaces.resting.borrow_mut().resume(Instant::now());
        }
    }

    pub fn is_paused(&self) -> bool {
        self.link.isPaused()
    }
}

impl Drop for MetalFrameSource {
    fn drop(&mut self) {
        self.link.invalidate();
    }
}
