//! Notification queue shown by the island (timer, reminders, prayer, ...).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Timer,
    Stand,
    Sleep,
    Prayer,
    Water,
    Info,
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub kind: NoticeKind,
    pub title: String,
    pub body: String,
}

/// Oldest first; capped so a runaway source can't grow it forever.
#[derive(Default)]
pub struct NoticeQueue {
    items: Vec<Notice>,
}

const CAP: usize = 8;

impl NoticeQueue {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn push(&mut self, n: Notice) {
        if self.items.len() >= CAP {
            self.items.remove(0);
        }
        self.items.push(n);
    }
    /// The notice to show first.
    pub fn current(&self) -> Option<&Notice> {
        self.items.first()
    }
    /// Dismisses the current notice.
    pub fn dismiss(&mut self) {
        if !self.items.is_empty() {
            self.items.remove(0);
        }
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn n(t: &str) -> Notice {
        Notice { kind: NoticeKind::Info, title: t.into(), body: String::new() }
    }
    #[test]
    fn fifo_and_cap() {
        let mut q = NoticeQueue::new();
        for i in 0..12 {
            q.push(n(&i.to_string()));
        }
        assert_eq!(q.len(), CAP);
        assert_eq!(q.current().unwrap().title, "4");
        q.dismiss();
        assert_eq!(q.current().unwrap().title, "5");
        while !q.is_empty() {
            q.dismiss();
        }
        assert!(q.current().is_none());
        q.dismiss();
    }
}
