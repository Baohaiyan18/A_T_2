//! Đổi tên file trên Drive thành tên hợp lệ trên máy và ngược lại.
//!
//! Port rút gọn từ rclone `lib/encoder` (MIT), bộ mã hoá cho Windows:
//! `EncodeWin | EncodeBackSlash | EncodeCtl | EncodeRightSpace | EncodeRightPeriod`,
//! cộng `EncodeSlash` vì tên trên Drive được phép chứa `/`.
//!
//! - `: ? " * < > | \ /` → ký tự full-width (U+FF1A …)
//! - ký tự điều khiển 0x01–0x1F → U+2401–U+241F
//! - khoảng trắng cuối tên → `␠`, dấu chấm cuối tên → `．`
//! - nếu tên vốn đã chứa các ký tự thay thế ở trên, chúng được đánh dấu bằng `‛`
//!   để giải mã trả lại đúng tên gốc.

const QUOTE: char = '‛';
const SYMBOL_OFFSET: u32 = '␀' as u32;
const FULL_OFFSET: u32 = 0xFEE0;

fn reserved(c: char) -> bool {
    matches!(c, ':' | '?' | '"' | '*' | '<' | '>' | '|' | '\\' | '/')
}

fn fullwidth(c: char) -> char {
    char::from_u32(c as u32 + FULL_OFFSET).unwrap()
}

fn is_fullwidth_of_reserved(c: char) -> bool {
    (c as u32)
        .checked_sub(FULL_OFFSET)
        .and_then(char::from_u32)
        .is_some_and(reserved)
}

fn is_ctl_symbol(c: char) -> bool {
    (SYMBOL_OFFSET + 1..=SYMBOL_OFFSET + 0x1F).contains(&(c as u32))
}

/// Có cần mã hoá theo quy tắc Windows trên hệ điều hành hiện tại không.
/// macOS chỉ cấm `/`, nhưng dùng chung một quy tắc giúp thư mục tải về
/// giống nhau trên mọi máy.
pub fn encode(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(name.len());
    for (i, &c) in chars.iter().enumerate() {
        let last = i + 1 == n;
        match c {
            c if reserved(c) => out.push(fullwidth(c)),
            c if (c as u32) >= 1 && (c as u32) <= 0x1F => {
                out.push(char::from_u32(SYMBOL_OFFSET + c as u32).unwrap())
            }
            ' ' if last => out.push('␠'),
            '.' if last => out.push('．'),
            c if c == QUOTE
                || is_fullwidth_of_reserved(c)
                || is_ctl_symbol(c)
                || (last && (c == '␠' || c == '．')) =>
            {
                out.push(QUOTE);
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

/// Giải mã tên trên máy về tên gốc trên Drive.
pub fn decode(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(name.len());
    let mut i = 0;
    while i < n {
        let c = chars[i];
        let last = i + 1 == n;
        if c == QUOTE && i + 1 < n {
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if is_fullwidth_of_reserved(c) {
            out.push(char::from_u32(c as u32 - FULL_OFFSET).unwrap());
        } else if is_ctl_symbol(c) {
            out.push(char::from_u32(c as u32 - SYMBOL_OFFSET).unwrap());
        } else if last && c == '␠' {
            out.push(' ');
        } else if last && c == '．' {
            out.push('.');
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_windows_reserved() {
        assert_eq!(encode("Báo cáo: Q1?"), "Báo cáo： Q1？");
        assert_eq!(encode(r#"a/b\c*"d"<e>|"#), "a／b＼c＊＂d＂＜e＞｜");
        assert_eq!(encode("tab\there"), "tab␉here");
        assert_eq!(encode("ten. "), "ten.␠");
        assert_eq!(encode("ten."), "ten．");
        assert_eq!(encode("Ảnh cưới 2026.jpg"), "Ảnh cưới 2026.jpg");
    }

    #[test]
    fn round_trips() {
        for s in [
            "Báo cáo: Q1?",
            "ten.",
            "ten ",
            "đã có ：sẵn",
            "‛quote",
            "kết thúc．",
            "kết thúc␠",
            "a/b",
            "bình thường.txt",
        ] {
            assert_eq!(decode(&encode(s)), s, "round trip {s:?} via {:?}", encode(s));
        }
    }

    #[test]
    fn preexisting_fullwidth_is_quoted() {
        assert_eq!(encode("x：y"), "x‛：y");
        assert_eq!(decode("x‛：y"), "x：y");
        assert_eq!(decode("x：y"), "x:y");
    }
}
