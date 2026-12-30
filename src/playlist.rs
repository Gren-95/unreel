//! The files to play and in which order.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    One,
    All,
}

#[derive(Debug, Default)]
pub struct Playlist {
    /// The files in play order.
    items: Vec<PathBuf>,
    /// For each of `items`, its place in the order the files were given in.
    origin: Vec<usize>,
    position: usize,
    shuffled: bool,
    pub repeat: Repeat,
}

impl Playlist {
    pub fn new(items: Vec<PathBuf>) -> Self {
        Self {
            origin: (0..items.len()).collect(),
            items,
            ..Self::default()
        }
    }

    /// The files in play order.
    pub fn items(&self) -> &[PathBuf] {
        &self.items
    }

    pub fn position(&self) -> usize {
        self.position
    }

    pub fn shuffled(&self) -> bool {
        self.shuffled
    }

    pub fn current(&self) -> Option<&Path> {
        self.items.get(self.position).map(PathBuf::as_path)
    }

    fn after(&self) -> Option<usize> {
        let next = self.position + 1;
        match self.repeat {
            _ if next < self.items.len() => Some(next),
            Repeat::All if !self.items.is_empty() => Some(0),
            _ => None,
        }
    }

    fn before(&self) -> Option<usize> {
        match self.repeat {
            _ if self.position > 0 => Some(self.position - 1),
            Repeat::All => self.items.len().checked_sub(1),
            _ => None,
        }
    }

    /// What plays by itself when the current file ends.
    pub fn peek_next(&self) -> Option<&Path> {
        match self.repeat {
            Repeat::One => self.current(),
            _ => self.after().map(|index| self.items[index].as_path()),
        }
    }

    pub fn has_next(&self) -> bool {
        self.after().is_some()
    }

    pub fn has_previous(&self) -> bool {
        self.before().is_some()
    }

    fn go(&mut self, index: Option<usize>) -> bool {
        if let Some(index) = index {
            self.position = index;
        }
        index.is_some()
    }

    /// Goes to the next file, as when the user asks for it; false at the end.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> bool {
        self.go(self.after())
    }

    pub fn previous(&mut self) -> bool {
        self.go(self.before())
    }

    /// Goes to the file at `index` of `items`.
    pub fn select(&mut self, index: usize) -> bool {
        self.go((index < self.items.len()).then_some(index))
    }

    /// Mixes the files with the current one first, or puts them back in the order they were given in.
    pub fn set_shuffle(&mut self, on: bool, seed: u64) {
        self.shuffled = on;
        if self.items.is_empty() {
            return;
        }
        let mut pairs: Vec<(usize, PathBuf)> = self.origin.drain(..).zip(self.items.drain(..)).collect();
        let current = pairs[self.position].0;
        if on {
            pairs.swap(0, self.position);
            mix(&mut pairs[1..], seed);
        } else {
            pairs.sort_by_key(|(origin, _)| *origin);
        }
        (self.origin, self.items) = pairs.into_iter().unzip();
        self.position = self.origin.iter().position(|origin| *origin == current).unwrap_or(0);
    }
}

/// Fisher-Yates over an xorshift generator: fair enough for music, and the same for the same seed.
fn mix<T>(items: &mut [T], seed: u64) {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    for last in (1..items.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        items.swap(last, (state % (last as u64 + 1)) as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(names: &[&str]) -> Playlist {
        Playlist::new(names.iter().map(PathBuf::from).collect())
    }

    fn current(list: &Playlist) -> &str {
        list.current().unwrap().to_str().unwrap()
    }

    #[test]
    fn should_stop_at_the_end_without_repeat() {
        let mut list = list(&["a", "b"]);
        assert!(!list.has_previous() && list.has_next());
        assert!(list.next());
        assert!(!list.next());
        assert_eq!(current(&list), "b");
        assert_eq!(list.peek_next(), None);
    }

    #[test]
    fn should_wrap_around_when_all_repeat() {
        let mut list = list(&["a", "b"]);
        list.repeat = Repeat::All;
        assert!(list.has_previous());
        assert!(list.previous());
        assert_eq!(current(&list), "b");
        assert_eq!(list.peek_next(), Some(Path::new("a")));
        assert!(list.next());
        assert_eq!(current(&list), "a");
    }

    #[test]
    fn should_repeat_one_file_by_itself_but_still_move_on_when_asked() {
        let mut list = list(&["a", "b"]);
        list.repeat = Repeat::One;
        assert_eq!(list.peek_next(), Some(Path::new("a")));
        assert!(list.next());
        assert_eq!(current(&list), "b");
    }

    #[test]
    fn should_shuffle_the_same_files_with_the_current_one_first() {
        let names = ["a", "b", "c", "d", "e", "f", "g", "h"];
        let mut shuffled = list(&names);
        shuffled.select(3);
        shuffled.set_shuffle(true, 7);
        assert!(shuffled.shuffled());
        assert_eq!((current(&shuffled), shuffled.position()), ("d", 0));
        let mut sorted = shuffled.items().to_vec();
        assert_ne!(sorted, list(&names).items());
        sorted.sort();
        assert_eq!(sorted, list(&names).items());

        let mut again = list(&names);
        again.select(3);
        again.set_shuffle(true, 7);
        assert_eq!(again.items(), shuffled.items());
    }

    #[test]
    fn should_go_back_to_the_first_order_at_the_current_file() {
        let names = ["a", "b", "c", "d"];
        let mut list = list(&names);
        list.set_shuffle(true, 3);
        list.next();
        let playing = current(&list).to_owned();
        list.set_shuffle(false, 0);
        assert_eq!(current(&list), playing);
        assert_eq!(list.items()[0], Path::new("a"));
        assert_eq!(names[list.position()], playing);
    }

    #[test]
    fn should_keep_the_place_when_the_same_file_is_listed_twice() {
        let mut list = list(&["a", "b", "a"]);
        list.select(2);
        list.set_shuffle(true, 5);
        list.set_shuffle(false, 0);
        assert_eq!(list.position(), 2);
    }

    #[test]
    fn should_do_nothing_when_empty() {
        let mut list = list(&[]);
        list.repeat = Repeat::All;
        list.set_shuffle(true, 1);
        assert!(!list.next() && !list.previous() && !list.select(0));
        assert!(!list.has_next() && !list.has_previous());
        assert_eq!((list.current(), list.peek_next()), (None, None));
    }
}
