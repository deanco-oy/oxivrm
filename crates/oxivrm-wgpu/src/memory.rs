//! Gives the GPU's memory back.
//!
//! Outside of browsers, the memory of a texture or a buffer comes back with its last handle. A browser
//! with WebGPU only notices that nobody needs it when it cleans up its own memory, which knows nothing
//! about the GPU's. A window that changes its size could fill up the graphics card before that.

use std::{cell::RefCell, collections::HashMap};

use wgpu::{Buffer, Texture, TextureView};

thread_local! {
    /// What nobody needs any more, by a number, until the GPU is done with it. In browsers, wgpu's
    /// handles can't go into its callback themselves, because they belong to one thread.
    static WAITING: RefCell<HashMap<u64, Things>> = RefCell::default();
}

/// Remembers what belongs to something, if that is needed here.
#[derive(Clone, Debug)]
pub(crate) struct Keeper(Option<wgpu::Queue>);

impl Keeper {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        // With WebGL, wgpu frees everything itself.
        let is_needed = cfg!(target_family = "wasm") && !crate::posing::needs_textures(device);
        Self(is_needed.then(|| queue.clone()))
    }

    /// Whoever keeps the result owns these. Nobody else may use them once it is dropped, except in
    /// commands that are sent off before the program lets the browser go on.
    pub fn keep<'a>(&self, owned: impl IntoIterator<Item = Owned<'a>>) -> Memory {
        let mut memory = Memory { queue: self.0.clone(), things: Things::default() };
        memory.add(owned);
        memory
    }
}

pub(crate) enum Owned<'a> {
    Texture(&'a Texture),
    Buffer(&'a Buffer),
}

impl<'a> From<&'a TextureView> for Owned<'a> {
    fn from(view: &'a TextureView) -> Self {
        Self::Texture(view.texture())
    }
}

impl<'a> From<&'a Buffer> for Owned<'a> {
    fn from(buffer: &'a Buffer) -> Self {
        Self::Buffer(buffer)
    }
}

#[derive(Debug, Default, PartialEq)]
struct Things {
    textures: Vec<Texture>,
    buffers: Vec<Buffer>,
}

/// Memory of the GPU that comes back when this is dropped.
#[derive(Debug, PartialEq)]
pub(crate) struct Memory {
    /// `None` where it comes back without help.
    queue: Option<wgpu::Queue>,
    things: Things,
}

impl Memory {
    pub fn add<'a>(&mut self, owned: impl IntoIterator<Item = Owned<'a>>) {
        if self.queue.is_none() {
            return;
        }
        for one in owned {
            match one {
                Owned::Texture(texture) => self.things.textures.push(texture.clone()),
                Owned::Buffer(buffer) => self.things.buffers.push(buffer.clone()),
            }
        }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        let Some(queue) = &self.queue else { return };
        let old = std::mem::take(&mut self.things);
        let number = WAITING.with_borrow_mut(|waiting| {
            let number = waiting.keys().max().map_or(0, |last| last + 1);
            waiting.insert(number, old);
            number
        });
        // Commands that use them may be written but not sent off yet, and those would then fail. The
        // browser calls this later, when the GPU has done what it was sent so far.
        queue.on_submitted_work_done(move || {
            let old = WAITING.with_borrow_mut(|waiting| waiting.remove(&number));
            let old = old.unwrap_or_default();
            old.textures.iter().for_each(Texture::destroy);
            old.buffers.iter().for_each(Buffer::destroy);
        });
    }
}
