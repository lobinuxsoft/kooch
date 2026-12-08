//! Room on demand: a list grows as it is filled and gives back half its room once it uses less than
//! half, so a burst does not hold its peak for the rest of the session.

/// Halves the room `list` holds once it uses less than half of it.
pub(crate) fn shed_half<T>(list: &mut Vec<T>) {
    let room = list.capacity();
    if list.len() < room / 2 {
        list.shrink_to(room / 2);
    }
}
