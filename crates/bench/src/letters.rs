//! Results under letters in a random order, so that nobody can tell whose a result is.

use std::hash::{BuildHasher, RandomState};

/// `A` to `Z`, then `AA` and on.
pub fn letter(n: usize) -> String {
    let last = char::from(b'A' + (n % 26) as u8);
    match n / 26 {
        0 => last.into(),
        before => letter(before - 1) + &last.to_string(),
    }
}

pub fn shuffled<T>(items: Vec<T>) -> Vec<T> {
    let random = RandomState::new();
    let mut keyed: Vec<(u64, T)> = items
        .into_iter()
        .enumerate()
        .map(|(i, item)| (random.hash_one(i), item))
        .collect();
    keyed.sort_by_key(|(key, _)| *key);
    keyed.into_iter().map(|(_, item)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_their_order_are_of_each_draw() {
        assert_eq!(
            [0, 25, 26, 27, 52].map(letter),
            ["A", "Z", "AA", "AB", "BA"]
        );
        let items: Vec<u32> = (0..50).collect();
        let (first, second) = (shuffled(items.clone()), shuffled(items.clone()));
        assert_ne!(first, second);
        let mut sorted = first;
        sorted.sort_unstable();
        assert_eq!(sorted, items);
    }
}
