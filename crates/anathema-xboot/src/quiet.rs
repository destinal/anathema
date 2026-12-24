//! A start without text. With `-v` in the boot arguments the loader and the kernel write what they do on the screen.
//! Without it the kernel draws only its thin bar, so the loader keeps quiet as well: the PC maker's logo, which the
//! firmware leaves on the screen, then stands over that bar. The lines are kept, and shown when somebody presses V.

use alloc::string::String;

/// Whether a start with these boot arguments shows its text.
pub fn wants_text(args: &str) -> bool {
    args.split_whitespace().any(|a| a == "-v")
}

/// The boot arguments with the kernel's text on.
pub fn with_text(args: &str) -> String {
    if wants_text(args) {
        args.into()
    } else if args.trim().is_empty() {
        "-v".into()
    } else {
        alloc::format!("-v {}", args.trim())
    }
}

/// The key that turns the text on during a quiet start.
pub fn is_text_key(c: char) -> bool {
    matches!(c, 'v' | 'V')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_argument_itself_counts() {
        assert!(wants_text("-v keepsyms=1"));
        assert!(wants_text("keepsyms=1 -v\n"));
        for quiet in ["", "keepsyms=1 serial=3", "-verbose", "x=-v", "-V", "anx-v"] {
            assert!(!wants_text(quiet), "{quiet}");
        }
    }

    #[test]
    fn text_is_added_once_and_keeps_the_rest() {
        assert_eq!(with_text("keepsyms=1 rd=uuid"), "-v keepsyms=1 rd=uuid");
        assert_eq!(with_text("keepsyms=1 -v"), "keepsyms=1 -v");
        assert_eq!(with_text(" "), "-v");
        assert!(wants_text(&with_text("-verbose")));
    }

    #[test]
    fn v_in_both_cases() {
        assert!(is_text_key('v') && is_text_key('V'));
        assert!(!is_text_key('\r') && !is_text_key('c'));
    }
}
