//! Flick reserved keywords and identifier classification rules.

use core::fmt;

/// Every reserved keyword of the Flick language.
///
/// None of these may be used as ordinary identifiers in Flick or FLN. Four
/// keywords remain valid as explicit record field labels (see
/// [`Keyword::is_record_label`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Keyword {
    /// `as`
    As,
    /// `assert`
    Assert,
    /// `await`
    Await,
    /// `break`
    Break,
    /// `catch`
    Catch,
    /// `class`
    Class,
    /// `continue`
    Continue,
    /// `deriving`
    Deriving,
    /// `do`
    Do,
    /// `echo`
    Echo,
    /// `else`
    Else,
    /// `error`
    Error,
    /// `exposing`
    Exposing,
    /// `false`
    False,
    /// `for`
    For,
    /// `forall`
    Forall,
    /// `foreign`
    Foreign,
    /// `from`
    From,
    /// `fun`
    Fun,
    /// `if`
    If,
    /// `ignore`
    Ignore,
    /// `import`
    Import,
    /// `in`
    In,
    /// `instance`
    Instance,
    /// `kind`
    Kind,
    /// `lazy`
    Lazy,
    /// `let`
    Let,
    /// `match`
    Match,
    /// `module`
    Module,
    /// `mut`
    Mut,
    /// `none`
    None,
    /// `not`
    Not,
    /// `opaque`
    Opaque,
    /// `orelse`
    OrElse,
    /// `provide`
    Provide,
    /// `rec`
    Rec,
    /// `scope`
    Scope,
    /// `service`
    Service,
    /// `task`
    Task,
    /// `then`
    Then,
    /// `todo`
    Todo,
    /// `true`
    True,
    /// `try`
    Try,
    /// `type`
    Type,
    /// `when`
    When,
    /// `where`
    Where,
    /// `with`
    With,
    /// `yield`
    Yield,
}

impl Keyword {
    /// All 48 Flick reserved keywords in lexicographic order.
    pub const ALL: &[Self] = &[
        Self::As,
        Self::Assert,
        Self::Await,
        Self::Break,
        Self::Catch,
        Self::Class,
        Self::Continue,
        Self::Deriving,
        Self::Do,
        Self::Echo,
        Self::Else,
        Self::Error,
        Self::Exposing,
        Self::False,
        Self::For,
        Self::Forall,
        Self::Foreign,
        Self::From,
        Self::Fun,
        Self::If,
        Self::Ignore,
        Self::Import,
        Self::In,
        Self::Instance,
        Self::Kind,
        Self::Lazy,
        Self::Let,
        Self::Match,
        Self::Module,
        Self::Mut,
        Self::None,
        Self::Not,
        Self::Opaque,
        Self::OrElse,
        Self::Provide,
        Self::Rec,
        Self::Scope,
        Self::Service,
        Self::Task,
        Self::Then,
        Self::Todo,
        Self::True,
        Self::Try,
        Self::Type,
        Self::When,
        Self::Where,
        Self::With,
        Self::Yield,
    ];

    /// Parses a Flick reserved keyword from its exact spelling.
    #[inline]
    pub fn parse(word: &str) -> Option<Self> {
        let bytes = word.as_bytes();
        if !(2..=8).contains(&bytes.len()) || !bytes[0].is_ascii_lowercase() {
            return None;
        }
        match word {
            "as" => Some(Self::As),
            "assert" => Some(Self::Assert),
            "await" => Some(Self::Await),
            "break" => Some(Self::Break),
            "catch" => Some(Self::Catch),
            "class" => Some(Self::Class),
            "continue" => Some(Self::Continue),
            "deriving" => Some(Self::Deriving),
            "do" => Some(Self::Do),
            "echo" => Some(Self::Echo),
            "else" => Some(Self::Else),
            "error" => Some(Self::Error),
            "exposing" => Some(Self::Exposing),
            "false" => Some(Self::False),
            "for" => Some(Self::For),
            "forall" => Some(Self::Forall),
            "foreign" => Some(Self::Foreign),
            "from" => Some(Self::From),
            "fun" => Some(Self::Fun),
            "if" => Some(Self::If),
            "ignore" => Some(Self::Ignore),
            "import" => Some(Self::Import),
            "in" => Some(Self::In),
            "instance" => Some(Self::Instance),
            "kind" => Some(Self::Kind),
            "lazy" => Some(Self::Lazy),
            "let" => Some(Self::Let),
            "match" => Some(Self::Match),
            "module" => Some(Self::Module),
            "mut" => Some(Self::Mut),
            "none" => Some(Self::None),
            "not" => Some(Self::Not),
            "opaque" => Some(Self::Opaque),
            "orelse" => Some(Self::OrElse),
            "provide" => Some(Self::Provide),
            "rec" => Some(Self::Rec),
            "scope" => Some(Self::Scope),
            "service" => Some(Self::Service),
            "task" => Some(Self::Task),
            "then" => Some(Self::Then),
            "todo" => Some(Self::Todo),
            "true" => Some(Self::True),
            "try" => Some(Self::Try),
            "type" => Some(Self::Type),
            "when" => Some(Self::When),
            "where" => Some(Self::Where),
            "with" => Some(Self::With),
            "yield" => Some(Self::Yield),
            _ => None,
        }
    }

    /// Returns the exact source spelling of this keyword.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::As => "as",
            Self::Assert => "assert",
            Self::Await => "await",
            Self::Break => "break",
            Self::Catch => "catch",
            Self::Class => "class",
            Self::Continue => "continue",
            Self::Deriving => "deriving",
            Self::Do => "do",
            Self::Echo => "echo",
            Self::Else => "else",
            Self::Error => "error",
            Self::Exposing => "exposing",
            Self::False => "false",
            Self::For => "for",
            Self::Forall => "forall",
            Self::Foreign => "foreign",
            Self::From => "from",
            Self::Fun => "fun",
            Self::If => "if",
            Self::Ignore => "ignore",
            Self::Import => "import",
            Self::In => "in",
            Self::Instance => "instance",
            Self::Kind => "kind",
            Self::Lazy => "lazy",
            Self::Let => "let",
            Self::Match => "match",
            Self::Module => "module",
            Self::Mut => "mut",
            Self::None => "none",
            Self::Not => "not",
            Self::Opaque => "opaque",
            Self::OrElse => "orelse",
            Self::Provide => "provide",
            Self::Rec => "rec",
            Self::Scope => "scope",
            Self::Service => "service",
            Self::Task => "task",
            Self::Then => "then",
            Self::Todo => "todo",
            Self::True => "true",
            Self::Try => "try",
            Self::Type => "type",
            Self::When => "when",
            Self::Where => "where",
            Self::With => "with",
            Self::Yield => "yield",
        }
    }

    /// Returns `true` if Flick permits this keyword as an explicit record field label
    /// (`orelse`, `catch`, `echo`, or `todo`).
    pub const fn is_record_label(self) -> bool {
        self.is_parser_record_label() || self.is_debug_label()
    }

    /// Returns `true` for keywords that remain keyword tokens in Flick's lexer
    /// and are accepted by the parser as explicit record labels (`orelse`, `catch`).
    pub const fn is_parser_record_label(self) -> bool {
        matches!(self, Self::OrElse | Self::Catch)
    }

    /// Returns `true` for debugging keywords that Flick's lexer treats as
    /// identifiers in record-label and accessor contexts (`echo`, `todo`).
    pub const fn is_debug_label(self) -> bool {
        matches!(self, Self::Echo | Self::Todo)
    }
}

impl fmt::Display for Keyword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Reserved words of the Flick language in sorted order.
///
/// None of these may be used as ordinary identifiers in Flick or FLN. Four
/// words (`orelse`, `catch`, `echo`, and `todo`) remain valid as explicit
/// record field labels (see [`is_record_label_keyword`]).
pub const RESERVED_KEYWORDS: &[&str] = &[
    "as", "assert", "await", "break", "catch", "class", "continue", "deriving", "do", "echo",
    "else", "error", "exposing", "false", "for", "forall", "foreign", "from", "fun", "if",
    "ignore", "import", "in", "instance", "kind", "lazy", "let", "match", "module", "mut", "none",
    "not", "opaque", "orelse", "provide", "rec", "scope", "service", "task", "then", "todo",
    "true", "try", "type", "when", "where", "with", "yield",
];

/// Returns `true` if `word` is a reserved keyword in Flick.
#[inline]
pub fn is_reserved_keyword(word: &str) -> bool {
    Keyword::parse(word).is_some()
}

/// Returns `true` for reserved words that Flick still permits as explicit record field labels
/// (`orelse`, `catch`, `echo`, and `todo`).
#[inline]
pub fn is_record_label_keyword(word: &str) -> bool {
    Keyword::parse(word).is_some_and(Keyword::is_record_label)
}

/// Returns `true` if `ch` can start a lowercase Flick identifier (`[a-z_]`).
#[inline]
pub const fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_lowercase() || ch == '_'
}

/// Returns `true` if `ch` can start an uppercase Flick constructor or module name (`[A-Z]`).
#[inline]
pub const fn is_con_start(ch: char) -> bool {
    ch.is_ascii_uppercase()
}

/// Returns `true` if `ch` can continue a Flick identifier or constructor name (`[A-Za-z0-9_]`).
#[inline]
pub const fn is_ident_continue(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// The largest index a Flick numbered placeholder may have (`_255`).
pub const MAX_PLACEHOLDER_INDEX: u32 = 255;

/// Returns the trailing ASCII digits if `text` is a Flick numbered placeholder
/// (`_1`, `_02`, `_256`, ...): exact `_` followed by one or more ASCII digits.
///
/// Names such as `_1_value`, `value_1`, and bare `_` return `None`.
#[inline]
pub fn placeholder_digits(text: &str) -> Option<&str> {
    let digits = text.strip_prefix('_')?;
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then_some(digits)
}

/// Returns the 1-based index of a well-formed Flick numbered placeholder
/// (`_1`..=`_255`, with no leading zero).
#[inline]
pub fn placeholder_index(text: &str) -> Option<u32> {
    let digits = placeholder_digits(text)?;
    if digits.starts_with('0') || digits.len() > 3 {
        return None;
    }
    digits.parse().ok().filter(|&n| n <= MAX_PLACEHOLDER_INDEX)
}

/// Returns `true` if `text` has the lexical form of a Flick numbered
/// placeholder (`_` followed exclusively by ASCII digits, whether or not the
/// index is in `1..=255`).
///
/// Flick reserves all such tokens as placeholders; they may never be used as
/// identifiers or record field labels.
#[inline]
pub fn is_numbered_placeholder(text: &str) -> bool {
    placeholder_digits(text).is_some()
}

/// Returns `true` if `s` is a valid non-keyword lowercase identifier (not bare
/// `_` and not a numbered placeholder `_<digits>`).
#[inline]
pub fn is_valid_ident(s: &str) -> bool {
    let bytes = s.as_bytes();
    let Some((&first, rest)) = bytes.split_first() else {
        return false;
    };
    s != "_"
        && (first.is_ascii_lowercase() || first == b'_')
        && rest.iter().all(|&b| b.is_ascii_alphanumeric() || b == b'_')
        && !is_numbered_placeholder(s)
        && !is_reserved_keyword(s)
}

/// Returns `true` if `s` is a valid uppercase constructor or module segment name.
#[inline]
pub fn is_valid_con(s: &str) -> bool {
    let bytes = s.as_bytes();
    let Some((&first, rest)) = bytes.split_first() else {
        return false;
    };
    first.is_ascii_uppercase() && rest.iter().all(|&b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Returns `true` if `s` is a valid Flick module name (`App`, `App.Auth.Users`).
#[inline]
pub fn is_valid_module_name(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut seg_start = true;
    for &b in bytes {
        if seg_start {
            if !b.is_ascii_uppercase() {
                return false;
            }
            seg_start = false;
        } else if b == b'.' {
            seg_start = true;
        } else if !(b.is_ascii_alphanumeric() || b == b'_') {
            return false;
        }
    }
    !seg_start
}

/// Returns `true` if `s` is a valid Flick record field label.
///
/// Flick permits lowercase non-keyword identifiers, capitalized names, and the
/// four record-label keywords `orelse`, `catch`, `echo`, and `todo`.
#[inline]
pub fn is_valid_record_field(s: &str) -> bool {
    is_valid_ident(s) || is_valid_con(s) || is_record_label_keyword(s)
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString as _;

    use super::*;

    #[test]
    fn reserved_keywords_are_sorted_and_match_enum() {
        assert!(RESERVED_KEYWORDS.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(Keyword::ALL.len(), RESERVED_KEYWORDS.len());
        for (&kw, &word) in Keyword::ALL.iter().zip(RESERVED_KEYWORDS) {
            assert_eq!(kw.as_str(), word);
            assert_eq!(Keyword::parse(word), Some(kw));
            assert_eq!(kw.to_string(), word);
        }
        assert_eq!(Keyword::parse("host"), None);
    }

    #[test]
    fn keyword_and_field_classification() {
        assert!(is_reserved_keyword("type"));
        assert!(is_reserved_keyword("orelse"));
        assert!(is_reserved_keyword("catch"));
        assert!(is_reserved_keyword("echo"));
        assert!(is_reserved_keyword("todo"));
        assert!(!is_reserved_keyword("host"));

        assert!(Keyword::OrElse.is_parser_record_label());
        assert!(Keyword::Catch.is_parser_record_label());
        assert!(!Keyword::Echo.is_parser_record_label());
        assert!(Keyword::Echo.is_debug_label());
        assert!(Keyword::Todo.is_debug_label());

        assert!(is_valid_ident("host"));
        assert!(is_valid_ident("_private"));
        assert!(is_valid_ident("_1_value"));
        assert!(is_valid_ident("value_1"));
        assert!(!is_valid_ident("_"));
        assert!(!is_valid_ident("_0"));
        assert!(!is_valid_ident("_01"));
        assert!(!is_valid_ident("_1"));
        assert!(!is_valid_ident("_255"));
        assert!(!is_valid_ident("_256"));
        assert!(!is_valid_ident("type"));
        assert!(!is_valid_ident("User"));

        assert_eq!(placeholder_digits("_1"), Some("1"));
        assert_eq!(placeholder_digits("_01"), Some("01"));
        assert_eq!(placeholder_digits("_256"), Some("256"));
        assert_eq!(placeholder_digits("_"), None);
        assert_eq!(placeholder_digits("_1_value"), None);
        assert_eq!(placeholder_digits("value_1"), None);

        assert_eq!(placeholder_index("_1"), Some(1));
        assert_eq!(placeholder_index("_255"), Some(MAX_PLACEHOLDER_INDEX));
        assert_eq!(placeholder_index("_0"), None);
        assert_eq!(placeholder_index("_01"), None);
        assert_eq!(placeholder_index("_256"), None);
        assert!(is_numbered_placeholder("_1"));
        assert!(is_numbered_placeholder("_01"));
        assert!(!is_numbered_placeholder("_1_value"));

        assert!(is_valid_con("User"));
        assert!(is_valid_con("HTTP2"));
        assert!(!is_valid_con("user"));
        assert!(!is_valid_con(""));

        assert!(is_valid_module_name("App"));
        assert!(is_valid_module_name("App.Auth.Users"));
        assert!(!is_valid_module_name(""));
        assert!(!is_valid_module_name("App.users"));
        assert!(!is_valid_module_name("App..Users"));
        assert!(!is_valid_module_name(".App"));

        assert!(is_valid_record_field("host"));
        assert!(is_valid_record_field("Host"));
        assert!(is_valid_record_field("_1_value"));
        assert!(is_valid_record_field("value_1"));
        assert!(is_valid_record_field("orelse"));
        assert!(is_valid_record_field("catch"));
        assert!(is_valid_record_field("echo"));
        assert!(is_valid_record_field("todo"));
        assert!(!is_valid_record_field("type"));
        assert!(!is_valid_record_field("_"));
        assert!(!is_valid_record_field("_1"));
        assert!(!is_valid_record_field("_0"));
        assert!(!is_valid_record_field("_01"));
        assert!(!is_valid_record_field("_256"));
    }
}
