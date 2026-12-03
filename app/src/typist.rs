//! Types a search by itself at a person's pace, for recordings (`--type <text>`).
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Before the first letter, so that the empty window is seen.
const FIRST: Duration = Duration::from_millis(1300);

pub struct Typist {
    left: VecDeque<char>,
    due: Option<Instant>,
    /// Keeps the windows drawing for as long as it is held.
    _pulse: Arc<()>,
}

impl Typist {
    /// `pulse` is called often until everything is typed.
    pub fn new(text: &str, pulse: impl Fn() + Send + 'static) -> Typist {
        let held = Arc::new(());
        let seen = Arc::downgrade(&held);
        std::thread::spawn(move || {
            while seen.strong_count() > 0 {
                pulse();
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        Typist {
            left: text.chars().collect(),
            due: None,
            _pulse: held,
        }
    }

    pub fn done(&self) -> bool {
        self.left.is_empty()
    }

    /// The letter to type now, if it is time for one.
    pub fn next(&mut self, ready: bool, now: Instant) -> Option<char> {
        if !ready {
            return None;
        }
        if now < *self.due.get_or_insert(now + FIRST) {
            return None;
        }
        let c = self.left.pop_front()?;
        // A short rest after each word.
        let wait = if c == ' ' { 260 } else { 95 };
        self.due = Some(now + Duration::from_millis(wait));
        Some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_everything_in_order_once_ready() {
        let mut t = Typist::new("a b", || {});
        let mut now = Instant::now();
        assert!(t.next(false, now + FIRST * 2).is_none());
        let mut got = String::new();
        for _ in 0..300 {
            got.extend(t.next(true, now));
            now += Duration::from_millis(10);
        }
        assert!(t.done() && got == "a b");
        assert!(t.next(true, now + FIRST).is_none());
    }
}
