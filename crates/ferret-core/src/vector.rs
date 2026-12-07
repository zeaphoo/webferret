//! Small, exact vector arithmetic.
//!
//! The store keeps embeddings as little-endian `f32` blobs and compares them with a brute-force
//! cosine scan. There is no `sqlite-vec` here, so this module is the whole "vector database": the
//! same function decides `find_similar`, `cache mode=hybrid` and the context component, and it is
//! pure so a test can pin the arithmetic without a database or a network.
//!
//! A cosine is reported in `[-1, 1]`. Vectors of different lengths, an empty vector, or a vector
//! with no magnitude return `0.0` — "no signal" — rather than a number that looks like a score.
//! Callers must treat that as absence, not as "unrelated".

/// Cosine similarity in `[-1, 1]`, or `0.0` when the vectors cannot be compared.
///
/// A zero-length overlap is not a partial comparison: comparing the first `n` elements of two
/// different embeddings would produce a plausible number from unrelated dimensions.
pub fn cosine(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (x, y) in a.iter().zip(b) {
        let x = f64::from(*x);
        let y = f64::from(*y);
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    (dot / (na.sqrt() * nb.sqrt())).clamp(-1.0, 1.0)
}

/// `f32` components as little-endian bytes, for a SQLite `BLOB`.
pub fn to_bytes(vector: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vector.len() * 4);
    for value in vector {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// The inverse of [`to_bytes`]. A blob whose length is not a multiple of four is truncated to the
/// whole components it does hold: a corrupt tail is not a reason to drop a usable prefix.
pub fn from_bytes(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_vectors_are_one() {
        assert!((cosine(&[1.0, 2.0, 3.0], &[1.0, 2.0, 3.0]) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn opposite_vectors_are_minus_one() {
        assert!((cosine(&[1.0, 0.0], &[-1.0, 0.0]) + 1.0).abs() < 1e-12);
    }

    #[test]
    fn orthogonal_vectors_are_zero() {
        assert_eq!(cosine(&[1.0, 0.0], &[0.0, 1.0]), 0.0);
    }

    /// Different lengths are incomparable, not "compare the prefix".
    #[test]
    fn mismatched_lengths_have_no_signal() {
        assert_eq!(cosine(&[1.0, 0.0, 0.0], &[1.0, 0.0]), 0.0);
    }

    #[test]
    fn a_zero_vector_has_no_signal() {
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 1.0]), 0.0);
        assert_eq!(cosine(&[], &[]), 0.0);
    }

    #[test]
    fn bytes_round_trip() {
        let vector = vec![0.5f32, -1.25, 0.0, 3.5];
        assert_eq!(from_bytes(&to_bytes(&vector)), vector);
    }

    /// A blob with a trailing partial component keeps the whole ones it has.
    #[test]
    fn a_truncated_blob_keeps_its_whole_components() {
        let mut bytes = to_bytes(&[1.0, 2.0]);
        bytes.push(0x7f);
        assert_eq!(from_bytes(&bytes), vec![1.0, 2.0]);
    }
}
