//! MEMORY-SECRECY R3: wipe every freed Rust heap block before the C allocator gets it back
//! (`process.allocator.wipe_on_free`, off by default). Freed memory kept by glibc otherwise
//! still holds whatever was there (decrypted messages, model replies, tool results) until it is
//! reused.
//!
//! [`WipeOnFree`] wraps an inner allocator (the program uses `std::alloc::System`). The switch
//! is one process-wide atomic set once at the top of `main` (`memory::apply`), before any other
//! thread exists. Off, a free costs one relaxed atomic load and the inner allocator does the rest,
//! including in-place growth. On:
//! - `dealloc` wipes the whole block, then frees it;
//! - growing `realloc` allocates the new block, copies, wipes and frees the old one, so in-place
//!   growth is lost (one extra copy of the old bytes per growth; a `Vec` doubling copies each
//!   byte about once more in total);
//! - shrinking `realloc` wipes the tail first and lets the inner allocator shrink; glibc shrinks
//!   a heap block in place and an mmapped block with `mremap`, so no copy of the kept bytes is
//!   left behind. Over-aligned blocks (which glibc's `realloc` cannot keep aligned) take the
//!   copy-and-wipe path.
//!
//! Nothing here allocates or logs. Memory the C libraries (SQLite, zstd) allocate with `malloc`
//! directly is not covered; `process.allocator.perturb_byte` is the glibc-side option for it.
use std::alloc::{GlobalAlloc, Layout};
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether freed blocks are wiped; set once at process start.
static ON: AtomicBool = AtomicBool::new(false);

/// Switch the wipe on or off for this process. Call it once at the top of `main`, before any
/// other thread exists, so every free of the process sees the same value.
pub fn switch(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// Whether this process wipes freed blocks.
pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Largest alignment glibc's `malloc`/`realloc` guarantee on the 64-bit targets (16 bytes);
/// above it std's `System` reallocates by copying, which would leave the old block unwiped.
const MALLOC_ALIGN: usize = 16;

/// Zero `len` bytes at `ptr` so that the stores cannot be removed as dead before the block is
/// freed: after the fill, an empty assembly block receives the pointer and may read memory, so
/// the optimizer must assume the zeros are observed (the stores survive `-O`; see the security
/// spec, DATA-12, for the optimized-assembly check).
///
/// # Safety
/// `ptr` must be valid for writes of `len` bytes.
#[inline]
pub unsafe fn wipe(ptr: *mut u8, len: usize) {
    if len == 0 {
        return;
    }
    // SAFETY: the caller guarantees `ptr..ptr+len` is writable memory it owns.
    unsafe { std::ptr::write_bytes(ptr, 0, len) };
    #[cfg(any(
        target_arch = "x86_64",
        target_arch = "x86",
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "riscv64"
    ))]
    // SAFETY: an empty assembly block: it executes no instruction, touches no stack or flags,
    // and only takes the pointer as an input. Without `nomem` the compiler must assume it reads
    // the memory behind the pointer, which keeps the zero stores above.
    unsafe {
        std::arch::asm!("/* {0} */", in(reg) ptr, options(nostack, preserves_flags, readonly));
    }
    #[cfg(not(any(
        target_arch = "x86_64",
        target_arch = "x86",
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "riscv64"
    )))]
    {
        // Other targets: volatile byte stores, which the compiler may not remove.
        for offset in 0..len {
            // SAFETY: `offset < len`, inside the block the caller owns.
            unsafe { std::ptr::write_volatile(ptr.add(offset), 0) };
        }
    }
}

/// A global allocator that wipes freed blocks when [`switch`]ed on; `A` does the allocating.
pub struct WipeOnFree<A>(pub A);

// SAFETY: every method passes the caller's arguments unchanged to the inner allocator `A`, which
// upholds `GlobalAlloc`'s contract; the only additions are writes to blocks the caller is giving
// back (still owned by the caller at that point) and, on growth, an allocate-copy-free sequence
// built from `A`'s own calls with the layouts `A` handed out.
unsafe impl<A: GlobalAlloc> GlobalAlloc for WipeOnFree<A> {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: same contract as the caller's: `layout` has a non-zero size.
        unsafe { self.0.alloc(layout) }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: same contract as the caller's.
        unsafe { self.0.alloc_zeroed(layout) }
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ON.load(Ordering::Relaxed) {
            // SAFETY: `ptr` is a live block of `layout.size()` bytes the caller is giving back.
            unsafe { wipe(ptr, layout.size()) };
        }
        // SAFETY: `ptr` and `layout` are the caller's, from this allocator (so from `A`).
        unsafe { self.0.dealloc(ptr, layout) }
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if !ON.load(Ordering::Relaxed) {
            // SAFETY: the caller's arguments, unchanged.
            return unsafe { self.0.realloc(ptr, layout, new_size) };
        }
        let old_size = layout.size();
        let align = layout.align();
        if new_size <= old_size && align <= MALLOC_ALIGN && align <= new_size {
            // SAFETY: `new_size..old_size` lies inside the caller's live block.
            unsafe { wipe(ptr.add(new_size), old_size - new_size) };
            // SAFETY: the caller's arguments; glibc shrinks this block without copying it.
            return unsafe { self.0.realloc(ptr, layout, new_size) };
        }
        // SAFETY: the caller guarantees `new_size`, rounded up to `align`, does not overflow
        // `isize`, so this layout is valid.
        let new_layout = unsafe { Layout::from_size_align_unchecked(new_size, align) };
        // SAFETY: `new_layout` has a non-zero size (the caller's `new_size` is non-zero).
        let new_ptr = unsafe { self.0.alloc(new_layout) };
        if !new_ptr.is_null() {
            // SAFETY: both blocks are live, distinct and at least `min` bytes long; then the
            // old block, still the caller's, is wiped and given back with its own layout.
            unsafe {
                std::ptr::copy_nonoverlapping(ptr, new_ptr, old_size.min(new_size));
                wipe(ptr, old_size);
                self.0.dealloc(ptr, layout);
            }
        }
        new_ptr
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The tests switch the process-wide flag; one at a time.
    static SWITCH: Mutex<()> = Mutex::new(());

    /// A test allocator underneath: before it frees a block it records whether every byte was
    /// zero, so no freed memory is ever read. Blocks come from `System`.
    struct Checking {
        frees: Mutex<Vec<(usize, bool)>>,
    }

    unsafe impl GlobalAlloc for Checking {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            // SAFETY (test): a live block this test allocated with this layout.
            unsafe { std::alloc::System.alloc(layout) }
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            // SAFETY (test): the block is still live; it is freed only after this read.
            let zero = unsafe { std::slice::from_raw_parts(ptr, layout.size()) }
                .iter()
                .all(|byte| *byte == 0);
            self.frees.lock().unwrap().push((layout.size(), zero));
            // SAFETY (test): a live block this test allocated with this layout.
            unsafe { std::alloc::System.dealloc(ptr, layout) }
        }
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            // A shrink in place, as glibc does: the block keeps its address (System's realloc
            // may move it, which the wrapper must not rely on for a test).
            if new_size <= layout.size() {
                return ptr;
            }
            // SAFETY (test): a live block this test allocated with this layout.
            unsafe { std::alloc::System.realloc(ptr, layout, new_size) }
        }
    }

    fn checking() -> WipeOnFree<Checking> {
        WipeOnFree(Checking {
            frees: Mutex::new(Vec::new()),
        })
    }

    fn filled(allocator: &WipeOnFree<Checking>, size: usize) -> (*mut u8, Layout) {
        let layout = Layout::from_size_align(size, 8).unwrap();
        // SAFETY (test): a live block this test allocated with this layout.
        let ptr = unsafe { allocator.alloc(layout) };
        assert!(!ptr.is_null());
        // SAFETY (test): a live block this test allocated with this layout.
        unsafe { std::ptr::write_bytes(ptr, 0xA5, size) };
        (ptr, layout)
    }

    #[test]
    fn freed_blocks_are_wiped_when_on_and_untouched_when_off() {
        let _one = SWITCH
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let allocator = checking();
        switch(true);
        let (ptr, layout) = filled(&allocator, 4096);
        // SAFETY (test): a live block this test allocated with this layout.
        unsafe { allocator.dealloc(ptr, layout) };
        switch(false);
        let (ptr, layout) = filled(&allocator, 4096);
        // SAFETY (test): a live block this test allocated with this layout.
        unsafe { allocator.dealloc(ptr, layout) };
        assert_eq!(
            *allocator.0.frees.lock().unwrap(),
            [(4096, true), (4096, false)]
        );
    }

    #[test]
    fn a_moving_realloc_wipes_the_old_block_and_keeps_the_content() {
        let _one = SWITCH
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let allocator = checking();
        switch(true);
        let (ptr, layout) = filled(&allocator, 64);
        // SAFETY (test): a live block this test allocated with this layout.
        let grown = unsafe { allocator.realloc(ptr, layout, 1 << 20) };
        switch(false);
        assert!(!grown.is_null());
        // SAFETY (test): a live block this test allocated with this layout.
        let kept = unsafe { std::slice::from_raw_parts(grown, 64) };
        assert!(kept.iter().all(|byte| *byte == 0xA5));
        assert_eq!(*allocator.0.frees.lock().unwrap(), [(64, true)]);
        // SAFETY (test): a live block this test allocated with this layout.
        unsafe { allocator.dealloc(grown, Layout::from_size_align(1 << 20, 8).unwrap()) };
    }

    #[test]
    fn a_shrink_in_place_wipes_the_tail_and_keeps_the_head() {
        let _one = SWITCH
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let allocator = checking();
        switch(true);
        let (ptr, layout) = filled(&allocator, 256);
        // SAFETY (test): a live block this test allocated with this layout.
        let shrunk = unsafe { allocator.realloc(ptr, layout, 100) };
        switch(false);
        assert_eq!(shrunk, ptr);
        // The tail is still inside the block this test owns (256 bytes allocated).
        // SAFETY (test): a live block this test allocated with this layout.
        let block = unsafe { std::slice::from_raw_parts(ptr, 256) };
        assert!(block[..100].iter().all(|byte| *byte == 0xA5));
        assert!(block[100..].iter().all(|byte| *byte == 0));
        // SAFETY (test): a live block this test allocated with this layout.
        unsafe { std::alloc::System.dealloc(ptr, layout) };
    }

    #[test]
    fn off_leaves_realloc_to_the_inner_allocator() {
        let _one = SWITCH
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let allocator = checking();
        switch(false);
        let (ptr, layout) = filled(&allocator, 256);
        // SAFETY (test): a live block this test allocated with this layout.
        let shrunk = unsafe { allocator.realloc(ptr, layout, 100) };
        // SAFETY (test): a live block this test allocated with this layout.
        let block = unsafe { std::slice::from_raw_parts(shrunk, 256) };
        assert!(block.iter().all(|byte| *byte == 0xA5));
        assert!(allocator.0.frees.lock().unwrap().is_empty());
        // SAFETY (test): a live block this test allocated with this layout.
        unsafe { std::alloc::System.dealloc(ptr, layout) };
    }
}
