use std::{ops::Deref, sync::OnceLock};

#[cfg(not(target_family = "wasm"))]
type Make<T> = Box<dyn Fn() -> T + Send + Sync>;
/// What browsers draw with belongs to one thread.
#[cfg(target_family = "wasm")]
type Make<T> = Box<dyn Fn() -> T>;

/// A pipeline that is made when it is first used. Most avatars need only some of them, and
/// making them all takes longer than anything else at the start.
pub(crate) struct Lazy<T> {
    made: OnceLock<T>,
    make: Make<T>,
}

impl<T> Lazy<T> {
    #[cfg(not(target_family = "wasm"))]
    pub fn new(make: impl Fn() -> T + Send + Sync + 'static) -> Self {
        Self { made: OnceLock::new(), make: Box::new(make) }
    }

    #[cfg(target_family = "wasm")]
    pub fn new(make: impl Fn() -> T + 'static) -> Self {
        Self { made: OnceLock::new(), make: Box::new(make) }
    }

    pub fn is_ready(&self) -> bool {
        self.made.get().is_some()
    }

    pub fn prepare(&self) {
        let _: &T = self;
    }

    /// Makes it without keeping it.
    pub fn rehearse(&self) {
        if !self.is_ready() {
            (self.make)();
        }
    }
}

impl<T> Deref for Lazy<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.made.get_or_init(&self.make)
    }
}
