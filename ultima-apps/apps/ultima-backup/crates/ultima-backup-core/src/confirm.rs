//! The typed confirmation the UI demands before a factory reset.

/// What the person must type, exactly, to enable the reset button.
pub const RESET_PHRASE: &str = "RESET THIS PC";

/// True only if `typed` is the phrase, ignoring surrounding spaces. Case matters, so a
/// half-hearted lowercase entry does not count.
pub fn reset_confirmed(typed: &str) -> bool {
    typed.trim() == RESET_PHRASE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_phrase_confirms() {
        assert!(reset_confirmed("RESET THIS PC"));
        assert!(reset_confirmed("  RESET THIS PC \n"));
        assert!(!reset_confirmed(""));
        assert!(!reset_confirmed("reset this pc"));
        assert!(!reset_confirmed("RESET THIS"));
        assert!(!reset_confirmed("RESET THIS PC NOW"));
        assert!(!reset_confirmed("RESET  THIS PC"));
        assert!(!reset_confirmed("yes"));
    }
}
