//! A holder for secret bytes (keys, passwords) that wipes them when dropped.
//!
//! [`SecretBytes`] owns its buffer and overwrites all of it, spare capacity included, with
//! zeros when it is dropped (`zeroize`, whose writes the compiler may not remove), so a freed
//! key or password does not stay readable in the allocator's kept free memory. It has no
//! `Debug`, `Display` or `Clone`: the value is reached only through [`SecretBytes::expose`],
//! and a copy needs an explicit `SecretBytes::new(secret.expose().to_vec())`. Copies made
//! elsewhere (a `serde_json::Value`, a request body, a third-party type) are not covered.

use zeroize::Zeroize;
pub use zeroize::ZeroizeOnDrop;

/// Secret bytes, wiped when dropped.
pub struct SecretBytes(Vec<u8>);

impl SecretBytes {
    /// Take ownership of `bytes`; no copy is made.
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// `len` zero bytes, to be filled through [`SecretBytes::expose_mut`].
    pub fn zeroed(len: usize) -> Self {
        Self(vec![0; len])
    }

    /// The secret, borrowed.
    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    /// The secret, borrowed for writing in place (its length cannot change).
    pub fn expose_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }

    /// Number of bytes.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are no bytes.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<String> for SecretBytes {
    /// Takes the string's own buffer; no copy is made.
    fn from(text: String) -> Self {
        Self(text.into_bytes())
    }
}

impl Drop for SecretBytes {
    fn drop(&mut self) {
        // Wipes every byte of the allocation (length and spare capacity), then empties it.
        self.0.zeroize();
        #[cfg(test)]
        hook::wiped(&self.0);
    }
}

impl ZeroizeOnDrop for SecretBytes {}

/// Compile-time proof that `T` wipes its secret state when dropped; used by tests of the
/// modules that keep keys in third-party types (for example `aes::Aes256` with its
/// `zeroize` feature).
pub fn wipes_on_drop<T: ZeroizeOnDrop>() {}

#[cfg(test)]
mod hook {
    use std::cell::RefCell;

    thread_local! {
        /// For each drop on this thread: the buffer's whole capacity, read before it is freed.
        pub static SEEN: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
    }

    /// Called at the end of `drop`, while the allocation is still owned: records every byte of
    /// its capacity (the test reads live memory, never freed memory). Takes the `Vec`, not a
    /// slice, because it needs the capacity.
    #[allow(clippy::ptr_arg)]
    pub fn wiped(buffer: &Vec<u8>) {
        let capacity = buffer.capacity();
        // SAFETY: the pointer is the live allocation of `buffer`, `capacity` bytes long, and
        // `zeroize` has just written every one of them, so all are initialised.
        let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr(), capacity) }.to_vec();
        SEEN.with(|seen| seen.borrow_mut().push(bytes));
    }
}

#[cfg(test)]
mod tests {
    use super::{hook, wipes_on_drop, SecretBytes};

    fn last_drop() -> Vec<u8> {
        hook::SEEN.with(|seen| seen.borrow_mut().pop().unwrap_or_default())
    }

    #[test]
    fn every_byte_is_zero_when_dropped() {
        let mut bytes = Vec::with_capacity(64);
        bytes.extend_from_slice(&[0xA5; 40]);
        let secret = SecretBytes::new(bytes);
        assert_eq!(secret.expose(), &[0xA5; 40][..]);
        drop(secret);
        let seen = last_drop();
        assert!(seen.len() >= 64, "the whole capacity is checked");
        assert!(seen.iter().all(|byte| *byte == 0));
    }

    #[test]
    fn a_password_string_is_wiped_in_place() {
        let password = String::from("correct horse battery staple");
        let pointer = password.as_ptr();
        let secret = SecretBytes::from(password);
        assert_eq!(secret.expose().as_ptr(), pointer, "no copy was made");
        drop(secret);
        assert!(last_drop().iter().all(|byte| *byte == 0));
    }

    #[test]
    fn a_filled_key_is_wiped() {
        let mut key = SecretBytes::zeroed(32);
        key.expose_mut().fill(7);
        assert_eq!(key.len(), 32);
        drop(key);
        let seen = last_drop();
        assert!(seen.len() >= 32 && seen.iter().all(|byte| *byte == 0));
    }

    #[test]
    fn the_holder_wipes_on_drop() {
        wipes_on_drop::<SecretBytes>();
    }
}
