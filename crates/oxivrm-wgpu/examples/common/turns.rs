//! Lets the tests of a program use the graphics card one after another.
//!
//! Vulkan's loader before 1.4.345 can crash when one thread opens or closes a device while another names an
//! object, which wgpu always does. Ubuntu 26.04 has such a loader. An app with one device is not affected.

use std::{
    cell::RefCell,
    sync::{Mutex, MutexGuard, PoisonError},
};

static CARD: Mutex<()> = Mutex::new(());

thread_local! {
    static TURN: RefCell<Option<MutexGuard<'static, ()>>> = const { RefCell::new(None) };
}

/// Waits until no other test uses the graphics card. The turn ends with the thread of the test, when everything
/// in the test is gone.
pub fn wait() {
    TURN.with_borrow_mut(|turn| {
        // A test that failed leaves nothing broken behind.
        turn.get_or_insert_with(|| CARD.lock().unwrap_or_else(PoisonError::into_inner));
    });
}
