//! A start without text. With `-v` in the boot arguments the loader and the kernel write what they do on the screen.
//! Without it the kernel draws only its thin bar, so the loader keeps quiet as well: the PC maker's logo, which the
//! firmware leaves on the screen, then stands over that bar. The lines are kept, and shown when somebody presses V. The start after a crash shows its
//! text by itself.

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

/// Whether the panic text the last run left in memory says that macOS crashed. A power cut leaves nothing to read, and
/// a run that ended in order left none.
pub fn crashed(panic_text: &[u8]) -> bool {
    panic_text.windows(6).any(|w| w == b"panic(")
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
    fn a_crash_is_told_from_an_ordinary_end() {
        assert!(crashed(b"panic(cpu 1 caller 0xffffff8006001bde): watchdog"));
        assert!(crashed(b"\0\0Debugger called\npanic(cpu 0"));
        for fine in [&b""[..], b"\0\0\0\0\0\0\0\0", b"panic", b"lock_panic_timeout: 0"] {
            assert!(!crashed(fine));
        }
    }

    #[test]
    fn v_in_both_cases() {
        assert!(is_text_key('v') && is_text_key('V'));
        assert!(!is_text_key('\r') && !is_text_key('c'));
    }
}
