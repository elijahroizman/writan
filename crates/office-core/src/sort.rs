//! Sorting without a copy of the sorting code for each type sorted, which is 4 to 9 KB of the
//! engine everyone downloads. For lists that are short, or sorted now and then: comparing goes
//! through a pointer. The standard sorts are for the rest.

use std::cmp::Ordering;

/// Sorts a list, keeping what compares equal in its order.
pub fn sort_by<T>(list: &mut [T], compare: impl Fn(&T, &T) -> Ordering) {
    if list.is_sorted_by(|a, b| compare(a, b) != Ordering::Greater) {
        return;
    }
    let mut from = order(list.len(), &|a, b| compare(&list[a], &list[b]));
    // What goes in each place is swapped into it, along each ring of places that swap theirs.
    for i in 0..list.len() {
        let mut at = i;
        loop {
            let next = std::mem::replace(&mut from[at], at);
            if next == i {
                break;
            }
            list.swap(at, next);
            at = next;
        }
    }
}

/// Which item goes in each place.
#[inline(never)]
fn order(count: usize, compare: &dyn Fn(usize, usize) -> Ordering) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by(|a, b| compare(*a, *b));
    order
}

#[cfg(test)]
mod tests {
    use super::sort_by;

    #[test]
    fn sorts_as_the_standard_library_does() {
        let mut next = 7u64;
        for len in (0..40).chain([200, 1000]) {
            for most in [1, 3, 1000] {
                let mut list: Vec<(u64, usize)> = Vec::new();
                for i in 0..len {
                    next = next.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    list.push(((next >> 33) % most, i));
                }
                let mut sorted = list.clone();
                sorted.sort_by_key(|x| x.0);
                sort_by(&mut list, |a, b| a.0.cmp(&b.0));
                assert_eq!(list, sorted);
            }
        }
    }
}
