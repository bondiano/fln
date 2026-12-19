#![no_main]

use fln_ast::{
    BigInt, Float, LayoutOptions, NumSuffix, ParseLimits, RenderMode, Span, Spanned,
    SpannedConstructor, SpannedField, SpannedValue, SpannedValueKind, StringStyle,
    parse_text_with_limits, try_pretty_spanned_text, try_pretty_text, try_render_spanned_text,
    try_render_text, validate_renderable, validate_spanned_renderable,
};
use libfuzzer_sys::fuzz_target;

const LIMITS: ParseLimits = ParseLimits {
    max_depth: 32,
    max_nodes: 2_000,
    max_collection_len: 128,
    max_input_size: 64 * 1024,
};

struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn next_u8(&mut self) -> u8 {
        if self.pos >= self.bytes.len() {
            return 0;
        }
        let b = self.bytes[self.pos];
        self.pos += 1;
        b
    }

    fn next_u64(&mut self) -> u64 {
        let mut buf = [0_u8; 8];
        for slot in &mut buf {
            *slot = self.next_u8();
        }
        u64::from_le_bytes(buf)
    }

    fn next_str(&mut self, max_len: usize) -> String {
        let len = (self.next_u8() as usize) % (max_len + 1);
        let mut s = String::with_capacity(len);
        for _ in 0..len {
            let b = self.next_u8();
            if b.is_ascii() {
                s.push(char::from(b));
            } else {
                s.push('λ');
            }
        }
        s
    }

    fn next_suffix(&mut self) -> Option<NumSuffix> {
        match self.next_u8() % 10 {
            0 => None,
            1 => Some(NumSuffix::Int8),
            2 => Some(NumSuffix::Int16),
            3 => Some(NumSuffix::Int32),
            4 => Some(NumSuffix::Int64),
            5 => Some(NumSuffix::UInt8),
            6 => Some(NumSuffix::UInt16),
            7 => Some(NumSuffix::UInt32),
            8 => Some(NumSuffix::UInt64),
            _ => Some(NumSuffix::Float32),
        }
    }

    fn next_spanned(&mut self, depth: usize) -> SpannedValue {
        let tag = if depth == 0 {
            self.next_u8() % 7
        } else {
            self.next_u8() % 11
        };
        let kind = match tag {
            0 => SpannedValueKind::Unit,
            1 => SpannedValueKind::Bool(self.next_u8() & 1 == 1),
            2 => {
                let raw_val = i128::from(self.next_u64() as i64);
                let suffix = self.next_suffix();
                let raw = (self.next_u8() & 1 == 1).then(|| self.next_str(16));
                SpannedValueKind::Int {
                    value: raw_val,
                    suffix,
                    raw,
                }
            }
            3 => {
                let n = i128::from(self.next_u64() as i64);
                let raw = (self.next_u8() & 1 == 1).then(|| self.next_str(16));
                SpannedValueKind::BigInt {
                    value: BigInt::from(n),
                    raw,
                }
            }
            4 => {
                let f = f64::from_bits(self.next_u64());
                let suffix = self.next_suffix();
                let raw = (self.next_u8() & 1 == 1).then(|| self.next_str(16));
                SpannedValueKind::Float {
                    value: Float::new(f),
                    suffix,
                    raw,
                }
            }
            5 => {
                let ch = char::from_u32(u32::from(self.next_u8())).unwrap_or('a');
                let raw = (self.next_u8() & 1 == 1).then(|| self.next_str(12));
                SpannedValueKind::Char { value: ch, raw }
            }
            6 => {
                let value = self.next_str(16);
                let style = match self.next_u8() % 3 {
                    0 => StringStyle::Standard,
                    1 => StringStyle::Raw {
                        hashes: usize::from(self.next_u8() % 4),
                    },
                    _ => StringStyle::Multiline,
                };
                let raw = (self.next_u8() & 1 == 1).then(|| self.next_str(20));
                SpannedValueKind::String { value, style, raw }
            }
            7 => {
                let len = (self.next_u8() % 4) as usize;
                let items = (0..len).map(|_| self.next_spanned(depth - 1)).collect();
                SpannedValueKind::Tuple(items)
            }
            8 => {
                let len = (self.next_u8() % 4) as usize;
                let items = (0..len).map(|_| self.next_spanned(depth - 1)).collect();
                SpannedValueKind::List(items)
            }
            9 => {
                let len = (self.next_u8() % 4) as usize;
                let fields = (0..len)
                    .map(|_| {
                        let name = self.next_str(8);
                        let value = self.next_spanned(depth - 1);
                        SpannedField {
                            name: Spanned::new(name, Span::new(0, 0)),
                            value,
                            span: Span::new(0, 0),
                        }
                    })
                    .collect();
                SpannedValueKind::Record(fields)
            }
            _ => {
                let path_len = (self.next_u8() % 3) as usize;
                let path = (0..path_len)
                    .map(|_| Spanned::new(self.next_str(6), Span::new(0, 0)))
                    .collect();
                let name = Spanned::new(self.next_str(6), Span::new(0, 0));
                let arg_len = (self.next_u8() % 3) as usize;
                let args = (0..arg_len).map(|_| self.next_spanned(depth - 1)).collect();
                SpannedValueKind::Constructor(SpannedConstructor { path, name, args })
            }
        };
        SpannedValue::new(kind, Span::new(0, 0))
    }
}

fuzz_target!(|data: &[u8]| {
    let mut cur = Cursor::new(data);
    let spanned = cur.next_spanned(3);
    let value = spanned.to_value();

    for mode in [RenderMode::Fln, RenderMode::StrictFlick] {
        if validate_renderable(&value, mode).is_ok() {
            let rendered = try_render_text(&value, mode)
                .expect("validated Value must render");
            let reparsed = parse_text_with_limits("v.fln", &rendered, LIMITS)
                .unwrap_or_else(|e| panic!("validated Value failed to reparse: {e}\n{rendered}"));
            assert_eq!(reparsed, value);

            let pretty = try_pretty_text(&value, LayoutOptions::flick(), mode)
                .expect("validated Value must pretty-print");
            let reparsed_p = parse_text_with_limits("vp.fln", &pretty, LIMITS)
                .unwrap_or_else(|e| panic!("validated pretty Value failed to reparse: {e}\n{pretty}"));
            assert_eq!(reparsed_p, value);
        }

        if validate_spanned_renderable(&spanned, mode).is_ok() {
            let rendered = try_render_spanned_text(&spanned, mode)
                .expect("validated SpannedValue must render");
            let reparsed = parse_text_with_limits("s.fln", &rendered, LIMITS)
                .unwrap_or_else(|e| {
                    panic!("validated SpannedValue failed to reparse: {e}\n{rendered}")
                });
            assert_eq!(reparsed, value);

            let pretty = try_pretty_spanned_text(&spanned, LayoutOptions::flick(), mode)
                .expect("validated SpannedValue must pretty-print");
            let reparsed_p = parse_text_with_limits("sp.fln", &pretty, LIMITS)
                .unwrap_or_else(|e| {
                    panic!("validated pretty SpannedValue failed to reparse: {e}\n{pretty}")
                });
            assert_eq!(reparsed_p, value);
        }
    }
});
