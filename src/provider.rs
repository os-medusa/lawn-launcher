// SPDX-License-Identifier: BSD-3-Clause
//! UI-thread visibility intent. Late async open completions cannot resurrect a hidden provider.
pub const INTERFACE: &str = "ru.medusium.lawn.Launcher1";
pub const OBJECT_PATH: &str = "/ru/medusium/lawn/Launcher";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Show,
    Hide,
    Toggle,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Open(u64),
    Close,
    Activate,
    Nothing,
}
#[derive(Default, Debug)]
pub struct Visibility {
    generation: u64,
    wanted: bool,
    open: bool,
    pending: bool,
}
impl Visibility {
    pub fn request(&mut self, request: Request) -> Change {
        let want = match request {
            Request::Show => true,
            Request::Hide => false,
            Request::Toggle => !self.wanted,
        };
        if want == self.wanted {
            return if want && self.open {
                Change::Activate
            } else {
                Change::Nothing
            };
        }
        self.generation = self.generation.wrapping_add(1);
        self.wanted = want;
        if want {
            self.pending = true;
            self.open = false;
            Change::Open(self.generation)
        } else {
            self.pending = false;
            self.open = false;
            Change::Close
        }
    }
    pub fn complete(&mut self, generation: u64, success: bool) -> bool {
        if !self.wanted || !self.pending || generation != self.generation {
            return false;
        }
        self.pending = false;
        self.open = success;
        if !success {
            self.wanted = false;
        }
        success
    }
    pub fn release(&mut self, generation: u64) -> bool {
        if self.generation != generation {
            return false;
        }
        self.wanted = false;
        self.open = false;
        self.pending = false;
        true
    }
    pub fn is_current(&self, generation: u64) -> bool {
        self.generation == generation && self.wanted
    }
    pub fn wanted(&self) -> bool {
        self.wanted
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_show_and_hide_toggle_are_idempotent() {
        let mut v = Visibility::default();
        assert_eq!(v.request(Request::Show), Change::Open(1));
        assert_eq!(v.request(Request::Show), Change::Nothing);
        assert!(v.complete(1, true));
        assert_eq!(v.request(Request::Show), Change::Activate);
        assert_eq!(v.request(Request::Toggle), Change::Close);
        assert_eq!(v.request(Request::Hide), Change::Nothing);
    }
    #[test]
    fn stale_completion_and_release_cannot_change_new_window() {
        let mut v = Visibility::default();
        assert_eq!(v.request(Request::Show), Change::Open(1));
        assert_eq!(v.request(Request::Hide), Change::Close);
        assert_eq!(v.request(Request::Show), Change::Open(3));
        assert!(!v.complete(1, true));
        assert!(!v.is_current(1));
        assert!(v.is_current(3));
        v.release(1);
        assert!(v.wanted());
        assert!(v.complete(3, true));
        v.release(3);
        assert!(!v.wanted());
    }
    #[test]
    fn failed_open_can_retry() {
        let mut v = Visibility::default();
        v.request(Request::Show);
        assert!(!v.complete(1, false));
        assert!(!v.wanted());
        assert_eq!(v.request(Request::Show), Change::Open(2));
    }
}
