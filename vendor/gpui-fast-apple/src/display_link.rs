//! Asks for a window's frames on macOS 14 and later: at once for a single one,
//! at each of the display's refreshes while they follow one another (see
//! [`crate::fast::frame_pace`]). Each takes its surface from the layer once
//! there is something to draw.
//!
//! A `CAMetalDisplayLink`, which hands out the surfaces itself, shows a key a
//! refresh or more later than this and keeps four full-window surfaces
//! instead of three.

use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send,
    rc::{Retained, Weak},
    runtime::{AnyClass, AnyObject},
    sel,
};
use objc2_core_foundation::CGSize;
use objc2_foundation::{NSArray, NSObject, NSRunLoop, NSRunLoopCommonModes, NSTimer};
use objc2_quartz_core::{CADisplayLink, CAMetalLayer};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

pub use crate::fast::frame_pace::FramePace;
use crate::fast::{
    frame_pace::Next,
    resting_surfaces::{Quiet, REST, RestingSurfaces},
};

/// What became of a frame that was asked for.
#[derive(Default)]
pub struct Frame {
    /// The surface it was drawn into, if there was anything to draw.
    pub surface: Option<usize>,
    /// Another one is wanted after it.
    pub more: bool,
}

struct TargetIvars {
    frames: Rc<Frames>,
}

define_class!(
    // SAFETY: `NSObject` has no subclassing requirements.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TargetIvars]
    struct Target;

    impl Target {
        #[unsafe(method(refresh:))]
        fn refresh(&self, _link: &CADisplayLink) {
            // The frame may close the window and drop everything that owns this.
            let frames = self.ivars().frames.clone();
            frames.draw();
        }
    }
);

impl Target {
    fn new(main_thread: MainThreadMarker, frames: Rc<Frames>) -> Retained<Self> {
        let this = Self::alloc(main_thread).set_ivars(TargetIvars { frames });
        // SAFETY: `NSObject`'s `init` is its designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Planned {
    No,
    Now,
    Later,
}

struct Frames {
    /// The view the layer belongs to. It owns the window's state, which owns
    /// this.
    view: Weak<AnyObject>,
    layer: Retained<CAMetalLayer>,
    /// Paused unless frames follow one another. Gone once the source is.
    link: RefCell<Option<Retained<CADisplayLink>>>,
    callback: Box<dyn Fn() -> Frame>,
    drawing: Cell<bool>,
    /// The next frame is on its way without the link.
    planned: Cell<Planned>,
    /// Counts the frames planned, so that one replaced by an earlier one knows.
    plan: Cell<u64>,
    pace: Rc<RefCell<FramePace>>,
    resting: RefCell<RestingSurfaces>,
    looking_later: Cell<bool>,
}

impl Frames {
    fn want(self: &Rc<Self>) {
        // A frame being drawn says itself whether another is wanted.
        if self.drawing.get() || self.planned.get() == Planned::Now || self.is_linked() {
            return;
        }
        let next = self.pace.borrow().next(Instant::now(), self.refresh_interval());
        // Only a key gets ahead of a frame that is already planned.
        if self.planned.get() == Planned::Later && next != Next::Now {
            return;
        }
        let wait = match next {
            Next::Link => return self.set_linked(true),
            Next::Now => None,
            Next::After(wait) => Some(wait),
        };
        self.planned.set(if wait.is_none() { Planned::Now } else { Planned::Later });
        let plan = self.plan.get() + 1;
        self.plan.set(plan);
        let this = Rc::downgrade(self);
        let draw = move || {
            if let Some(this) = this.upgrade()
                && this.plan.get() == plan
            {
                this.planned.set(Planned::No);
                this.draw();
            }
        };
        let run_loop = NSRunLoop::mainRunLoop();
        // SAFETY: windows live on the main thread, whose run loop runs both
        // blocks there too.
        unsafe {
            match wait {
                // Once the event being handled is done with.
                None => run_loop.performInModes_block(
                    &NSArray::from_slice(&[NSRunLoopCommonModes]),
                    &block2::RcBlock::new(draw),
                ),
                Some(wait) => run_loop.addTimer_forMode(
                    &NSTimer::timerWithTimeInterval_repeats_block(
                        wait.as_secs_f64(),
                        false,
                        &block2::RcBlock::new(move |_| draw()),
                    ),
                    NSRunLoopCommonModes,
                ),
            }
        }
    }

    fn draw(self: &Rc<Self>) {
        // Nothing takes surfaces off a hidden window, so asking for one could
        // block. The frame is asked for again when the window shows.
        if !self.is_visible() {
            self.set_linked(false);
            return;
        }
        if self.drawing.replace(true) {
            return;
        }
        let began = Instant::now();
        let frame = (self.callback)();
        let ended = Instant::now();
        self.drawing.set(false);
        if let Some(surface) = frame.surface {
            self.pace
                .borrow_mut()
                .drew(began, ended, self.refresh_interval());
            self.resting.borrow_mut().drew(ended, surface);
            self.look_after(REST);
        } else {
            self.pace.borrow_mut().drew_nothing(began, frame.more);
        }
        if !self.is_linked() {
            if frame.more {
                self.want();
            }
        } else if frame.surface.is_none() && !frame.more {
            self.set_linked(false);
            self.pace.borrow_mut().rest();
        }
    }

    fn is_linked(&self) -> bool {
        self.link.borrow().as_ref().is_some_and(|link| !link.isPaused())
    }

    fn set_linked(&self, linked: bool) {
        if let Some(link) = self.link.borrow().as_ref() {
            link.setPaused(!linked);
        }
    }

    fn window(&self) -> Option<Retained<AnyObject>> {
        let view = self.view.load()?;
        // SAFETY: `view` is an `NSView`, on the main thread.
        unsafe { msg_send![&*view, window] }
    }

    fn is_visible(&self) -> bool {
        const VISIBLE: usize = 1 << 1; // NSWindowOcclusionStateVisible
        self.window().is_some_and(|window| {
            // SAFETY: an `NSWindow`.
            let state: usize = unsafe { msg_send![&*window, occlusionState] };
            state & VISIBLE != 0
        })
    }

    fn refresh_interval(&self) -> Duration {
        // A window has no screen while displays are being rearranged.
        // SAFETY: an `NSWindow` and an `NSScreen`.
        let screen: Option<Retained<AnyObject>> = self
            .window()
            .and_then(|window| unsafe { msg_send![&*window, screen] });
        let a_second: isize =
            screen.map_or(0, |screen| unsafe { msg_send![&*screen, maximumFramesPerSecond] });
        Duration::from_secs_f64(1. / if a_second > 0 { a_second as f64 } else { 60. })
    }

    /// See [`crate::fast::resting_surfaces`].
    fn look_at_surfaces(self: &Rc<Self>) {
        if self.is_linked() || self.planned.get() != Planned::No || self.drawing.get() {
            self.look_after(REST);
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
        let this = Rc::downgrade(self);
        let block = block2::RcBlock::new(move |_| {
            if let Some(this) = this.upgrade() {
                this.looking_later.set(false);
                this.look_at_surfaces();
            }
        });
        // SAFETY: as in `want`.
        let timer = unsafe {
            NSTimer::scheduledTimerWithTimeInterval_repeats_block(delay.as_secs_f64(), false, &block)
        };
        timer.setTolerance(0.2);
    }
}

/// Asks for a window's frames on the main run loop, where GPUI renders.
pub struct MetalFrameSource {
    frames: Rc<Frames>,
    _main_thread: MainThreadMarker,
}

impl MetalFrameSource {
    /// Whether views have display links (macOS 14+).
    pub fn is_available() -> bool {
        AnyClass::get(c"NSView")
            .is_some_and(|view| view.instance_method(sel!(displayLinkWithTarget:selector:)).is_some())
    }

    /// Starts asking for frames of `view`, whose layer is `layer`: `callback`
    /// draws one if it is needed. `pace` outlives this, for the next one.
    /// Returns `None` where views have no display links.
    pub fn new(
        view: &AnyObject,
        layer: &CAMetalLayer,
        main_thread: MainThreadMarker,
        pace: Rc<RefCell<FramePace>>,
        callback: impl Fn() -> Frame + 'static,
    ) -> Option<Self> {
        if !Self::is_available() {
            return None;
        }
        let frames = Rc::new(Frames {
            view: Weak::from_retained(&view.retain()),
            layer: layer.retain(),
            link: RefCell::new(None),
            callback: Box::new(callback),
            drawing: Cell::new(false),
            planned: Cell::new(Planned::No),
            plan: Cell::new(0),
            pace,
            resting: RefCell::new(RestingSurfaces::new(Instant::now())),
            looking_later: Cell::new(false),
        });
        let target = Target::new(main_thread, frames.clone());
        // SAFETY: `view` is an `NSView`, `refresh:` takes the link, and the
        // marker confines all of it to the main thread. The link keeps its
        // target until it is invalidated, on drop.
        unsafe {
            let link: Retained<CADisplayLink> =
                msg_send![view, displayLinkWithTarget: &*target, selector: sel!(refresh:)];
            link.setPaused(true);
            link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes);
            *frames.link.borrow_mut() = Some(link);
        }
        frames.want();
        // The last source's look at the surfaces went with it.
        frames.look_after(REST);
        Some(Self {
            frames,
            _main_thread: main_thread,
        })
    }

    /// A frame is wanted: something changed, or the window shows again.
    pub fn want(&self) {
        self.frames.want();
    }

    /// The window is hidden: no frames until one is wanted.
    pub fn stop(&self) {
        self.frames.set_linked(false);
    }

    /// Whether a frame drawn now, not by the link, is less than a refresh after
    /// the last.
    pub fn is_early(&self) -> bool {
        !self.is_linked()
            && self
                .frames
                .pace
                .borrow()
                .is_early(Instant::now(), self.frames.refresh_interval())
    }

    /// Whether frames are being drawn at each refresh.
    pub fn is_linked(&self) -> bool {
        self.frames.is_linked()
    }

    /// Whether frames are following one another, paced by the link or, while
    /// someone types, by the clock.
    pub fn is_in_a_row(&self) -> bool {
        self.is_linked()
            || self
                .frames
                .pace
                .borrow()
                .follows(Instant::now(), self.frames.refresh_interval())
    }
}

impl Drop for MetalFrameSource {
    fn drop(&mut self) {
        if let Some(link) = self.frames.link.take() {
            link.invalidate();
        }
    }
}
