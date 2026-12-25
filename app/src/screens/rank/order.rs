//! The places of a ranking from before there were grades: the best first, and those that share a place together.

/// Where this run stands in the list of places.
pub fn at(order: &[Vec<String>], run: &str) -> Option<usize> {
    order.iter().position(|tie| tie.iter().any(|r| r == run))
}

/// The number of this place: after two that share the first comes the third.
pub fn number(order: &[Vec<String>], at: usize) -> usize {
    order.iter().take(at).map(Vec::len).sum::<usize>() + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_a_shared_place_the_number_goes_on() {
        let order = [vec!["a".into(), "b".into()], vec!["c".into()]];
        let place = |run| at(&order, run).map(|at| number(&order, at));
        assert_eq!(
            [place("b"), place("c"), place("d")],
            [Some(1), Some(3), None]
        );
    }
}
