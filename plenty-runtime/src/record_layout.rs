//! Class record layout shared by the compiler and descriptor walks.
//! Scalar alignment equals its width. Slots and flat payloads start on
//! 16-byte boundaries so nested records and their value words stay aligned.
#[derive(Clone)]
pub struct ClassLayout(usize);

impl ClassLayout {
    pub fn new(has_destructor: bool) -> Self {
        Self(usize::from(has_destructor) * 16)
    }

    /// Place the next field and return its byte offset from the record base.
    pub fn place(&mut self, scalar: Option<usize>, slot_or_payload: usize) -> usize {
        // All supported widths are powers of two. Avoid dynamic division
        // in descriptor walks, where the width is known only at runtime.
        let mask = scalar.unwrap_or(16) - 1;
        let start = (self.0 + mask) & !mask;
        self.0 = start + scalar.unwrap_or(slot_or_payload);
        start
    }

    /// Owners reserve whole words, including when a class sits in an array.
    pub fn bytes(&self) -> usize {
        self.0.next_multiple_of(16)
    }
}
