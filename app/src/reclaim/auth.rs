use std::sync::mpsc;

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_foundation::{NSError, NSString};
use objc2_local_authentication::{LAContext, LAPolicy};

pub fn is_available() -> bool {
    let context = unsafe { LAContext::new() };
    unsafe { context.canEvaluatePolicy_error(LAPolicy::DeviceOwnerAuthentication) }.is_ok()
}

pub fn authorize(is_required: bool, is_available: bool, reason: &str, evaluate: impl FnOnce(&str) -> bool) -> bool {
    if !is_required || !is_available {
        return true;
    }
    evaluate(reason)
}

pub fn ask_system(reason: &str) -> bool {
    let context = unsafe { LAContext::new() };
    let (tx, rx) = mpsc::channel();
    let reply = RcBlock::new(move |success: Bool, _error: *mut NSError| {
        let _ = tx.send(success.as_bool());
    });
    unsafe {
        context.evaluatePolicy_localizedReason_reply(
            LAPolicy::DeviceOwnerAuthentication,
            &NSString::from_str(reason),
            &reply,
        );
    }
    rx.recv().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn run(required: bool, available: bool, answer: bool) -> (bool, usize) {
        let asked = Cell::new(0);
        let allowed = authorize(required, available, "Delete 2 items", |_| {
            asked.set(asked.get() + 1);
            answer
        });
        (allowed, asked.get())
    }

    #[test]
    fn off_means_nobody_is_asked() {
        assert_eq!(run(false, true, false), (true, 0));
    }

    #[test]
    fn a_passed_prompt_lets_the_delete_run() {
        assert_eq!(run(true, true, true), (true, 1));
    }

    #[test]
    fn a_cancelled_prompt_stops_the_delete() {
        assert!(!run(true, true, false).0);
    }

    #[test]
    fn a_mac_that_cannot_ask_is_not_locked_out() {
        assert_eq!(run(true, false, false), (true, 0));
    }
}
