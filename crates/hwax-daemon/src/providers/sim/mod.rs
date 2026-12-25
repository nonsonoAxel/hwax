//! Test-only hardware simulator behind `pawnio::Module::exec`, so whole providers (probe, descriptors, poll) run
//! against simulated machines without driver or administrator rights. Every write is logged and classified when it
//! happens: anything that is not needed to *read* sensors is `Write::Forbidden` and fails the test.
//!
//! The port and ioctl rules follow the sources of PawnIO.Modules (LpcIO.p, SmbusPIIX4.p, SmbusI801.p, IntelMSR.p,
//! AMDFamily17.p). Chip behaviour is only what the providers rely on; it is a model, not a datasheet.
mod fixtures;
mod lpc;
pub(super) mod msr;
mod smbus;
mod tests;

use std::cell::RefCell;
use std::rc::Rc;

/// A simulated PawnIO module plus the hardware behind it. `None` is a failed ioctl.
pub(super) trait Device {
    fn exec(&self, func: &[u8], input: &[u64], out: &mut [u64]) -> Option<usize>;
}

trait Model {
    fn call(&mut self, func: &str, input: &[u64], out: &mut [u64]) -> Option<usize>;
}

/// Lets a test keep a handle on the machine the provider owns.
struct Shared<T>(Rc<RefCell<T>>);

impl<T> Shared<T> {
    fn new(t: T) -> Self {
        Shared(Rc::new(RefCell::new(t)))
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Shared(self.0.clone())
    }
}

impl<T: Model> Device for Shared<T> {
    fn exec(&self, func: &[u8], input: &[u64], out: &mut [u64]) -> Option<usize> {
        let name = func.strip_suffix(b"\0").expect("ioctl names are NUL terminated");
        self.0.borrow_mut().call(std::str::from_utf8(name).unwrap(), input, out)
    }
}

fn one(out: &mut [u64], v: u64) -> Option<usize> {
    *out.first_mut()? = v;
    Some(1)
}

/// One logged write. Every variant but `Forbidden` is something reading sensors legitimately needs.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Write {
    /// Configuration mode entry / exit byte on 0x2E/0x4E (or the ITE exit data byte).
    Key(u16, u8),
    /// Logical device select (configuration register 0x07).
    Ldn(u8),
    /// Cleared bit 4 (HWM I/O space lock) of configuration register 0x28, and nothing else.
    Unlock,
    /// Bank, index or page selection inside a monitoring window.
    Select(u16, u8),
    /// Cleared/kept only the bank bits of ITE EC register 0x06 (IT8655E / IT8665E).
    IteBank(u8),
    Forbidden(String),
}

#[track_caller]
fn assert_safe(log: &[Write]) {
    let bad: Vec<_> = log.iter().filter(|w| matches!(w, Write::Forbidden(_))).collect();
    assert!(bad.is_empty(), "forbidden accesses: {:#?}", &bad[..bad.len().min(10)]);
}

/// Simulated time: counters and the providers' sample timestamps advance only when a test says so.
pub(super) mod clock {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    thread_local! {
        static BASE: Instant = Instant::now();
        static OFFSET: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    }

    pub fn now() -> Instant {
        BASE.with(|b| *b) + OFFSET.get()
    }

    pub fn advance(seconds: f64) {
        OFFSET.set(OFFSET.get() + Duration::from_secs_f64(seconds));
    }
}
