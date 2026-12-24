//! The order the owner gives the results: the best first, and those that share a place together.

/// Ids of runs. No place is empty, and no run stands twice.
pub type Order = Vec<Vec<String>>;

/// Where this run stands in the list of places.
pub fn at(order: &Order, run: &str) -> Option<usize> {
    order.iter().position(|tie| tie.iter().any(|r| r == run))
}

/// The number of this place: after two that share the first comes the third. Also of the place below the last one.
pub fn number(order: &Order, at: usize) -> usize {
    order.iter().take(at).map(Vec::len).sum::<usize>() + 1
}

pub fn take_out(order: &mut Order, run: &str) {
    for tie in order.iter_mut() {
        tie.retain(|r| r != run);
    }
    order.retain(|tie| !tie.is_empty());
}

/// Gives this run place `number` for itself; the others move down. A number too large is the next free place.
pub fn put(order: &mut Order, run: &str, number: usize) {
    take_out(order, run);
    let at = (0..order.len()).find(|at| self::number(order, *at) >= number);
    order.insert(at.unwrap_or(order.len()), vec![run.to_owned()]);
}

/// One place up: before the one above, or out of a shared place to stand before it.
pub fn up(order: &mut Order, run: &str) {
    let Some(at) = at(order, run) else { return };
    if order[at].len() > 1 {
        order[at].retain(|r| r != run);
        order.insert(at, vec![run.to_owned()]);
    } else if at > 0 {
        order.swap(at, at - 1);
    }
}

/// One place down, as `up`.
pub fn down(order: &mut Order, run: &str) {
    let Some(at) = at(order, run) else { return };
    if order[at].len() > 1 {
        order[at].retain(|r| r != run);
        order.insert(at + 1, vec![run.to_owned()]);
    } else if at + 1 < order.len() {
        order.swap(at, at + 1);
    }
}

/// The place this run could share: the one above it, or the last one while it has none.
pub fn above(order: &Order, run: &str) -> Option<usize> {
    at(order, run).unwrap_or(order.len()).checked_sub(1)
}

pub fn share_above(order: &mut Order, run: &str) {
    if let Some(above) = above(order, run) {
        take_out(order, run);
        order[above].push(run.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(text: &str) -> Order {
        let places = text.split_whitespace();
        places
            .map(|tie| tie.chars().map(String::from).collect())
            .collect()
    }

    #[test]
    fn every_move_keeps_each_run_once_and_no_place_empty() {
        type Move = fn(&mut Order);
        let moves: [(&str, Move, &str); 12] = [
            ("", |o| put(o, "a", 1), "a"),
            ("a b", |o| put(o, "c", 1), "c a b"),
            // Two share the first place, so the next number is 3.
            ("ab c", |o| put(o, "d", 3), "ab d c"),
            ("ab c", |o| put(o, "a", 9), "b c a"),
            ("a b c", |o| up(o, "c"), "a c b"),
            ("ab c", |o| up(o, "b"), "b a c"),
            ("a b", |o| up(o, "a"), "a b"),
            ("ab c", |o| down(o, "a"), "b a c"),
            ("a b", |o| down(o, "b"), "a b"),
            ("a b c", |o| share_above(o, "c"), "a bc"),
            ("a b", |o| share_above(o, "c"), "a bc"),
            ("a b c", |o| take_out(o, "b"), "a c"),
        ];
        for (i, (before, change, after)) in moves.into_iter().enumerate() {
            let mut now = order(before);
            change(&mut now);
            assert_eq!(now, order(after), "move {i} of \"{before}\"");
        }
        let mut alone = order("a");
        share_above(&mut alone, "a");
        assert_eq!(alone, order("a"));
        let shared = order("ab c");
        assert_eq!([0, 1, 2].map(|at| number(&shared, at)), [1, 3, 4]);
    }
}
