//! Each UI thread and the workers that prepare its messages use the same
//! language. A change travels with the other commands to each worker.
use std::cell::Cell;
use std::sync::OnceLock;

static DISPLAY: OnceLock<Language> = OnceLock::new();

/// Called once in each process, before reading editor preferences.
pub fn set_display_language(language: Language) {
    let _ = DISPLAY.set(language);
    set(language);
}

pub fn display_language() -> Language {
    DISPLAY.get().copied().unwrap_or_default()
}

pub use capta_core::settings::Language;

thread_local! {
    static CURRENT: Cell<Language> = const { Cell::new(Language::English) };
}

pub fn current() -> Language {
    CURRENT.get()
}

pub fn korean() -> bool {
    current() == Language::Korean
}

pub fn set(language: Language) {
    CURRENT.set(language);
}

/// Keep both versions beside the control. Also accepts Windows string literals.
pub fn tr<T>(english: T, korean: T) -> T {
    current().pick(english, korean)
}

/// Format only the chosen message, checking both versions at compile time.
#[macro_export]
macro_rules! tr_format {
    ($english:literal, $korean:literal $(,)?) => {
        if $crate::language::korean() { format!($korean) } else { format!($english) }
    };
}
