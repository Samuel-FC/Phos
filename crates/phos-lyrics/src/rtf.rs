//! Plain text from RTF, as ProPresenter stores a slide's text (Cocoa RTF,
//! code page 1252). Formatting is dropped; paragraphs and line breaks
//! become `\n`.

/// The text of an RTF document, each line trimmed at its end.
pub fn to_text(rtf: &[u8]) -> String {
    let mut out = String::new();
    // Per group: whether its text is skipped, and how many characters
    // follow a `\u` (\ucN).
    let mut groups: Vec<(bool, usize)> = vec![(false, 1)];
    // Characters still to skip after a `\u`.
    let mut skip_chars = 0usize;
    let mut i = 0;
    let state = |groups: &Vec<(bool, usize)>| groups.last().copied().unwrap_or((false, 1));
    let push = |out: &mut String, c: char, skipping: bool, skip_chars: &mut usize| {
        if *skip_chars > 0 {
            *skip_chars -= 1;
        } else if !skipping {
            out.push(c);
        }
    };
    while i < rtf.len() {
        let (skipping, uc) = state(&groups);
        match rtf[i] {
            b'{' => {
                groups.push((skipping, uc));
                i += 1;
            }
            b'}' => {
                if groups.len() > 1 {
                    groups.pop();
                }
                skip_chars = 0;
                i += 1;
            }
            b'\r' | b'\n' => i += 1,
            b'\\' => {
                let Some(&next) = rtf.get(i + 1) else { break };
                match next {
                    b'\\' | b'{' | b'}' => {
                        push(&mut out, char::from(next), skipping, &mut skip_chars);
                        i += 2;
                    }
                    // Cocoa writes a line break as a backslash at the end
                    // of the line.
                    b'\n' | b'\r' => {
                        push(&mut out, '\n', skipping, &mut skip_chars);
                        i += 2;
                    }
                    b'~' => {
                        push(&mut out, ' ', skipping, &mut skip_chars);
                        i += 2;
                    }
                    b'_' => {
                        push(&mut out, '-', skipping, &mut skip_chars);
                        i += 2;
                    }
                    b'*' => {
                        if let Some(g) = groups.last_mut() {
                            g.0 = true;
                        }
                        i += 2;
                    }
                    b'\'' => {
                        let hex = rtf
                            .get(i + 2..i + 4)
                            .and_then(|h| std::str::from_utf8(h).ok());
                        if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                            push(&mut out, cp1252(byte), skipping, &mut skip_chars);
                        }
                        i += 4;
                    }
                    c if c.is_ascii_alphabetic() => {
                        let start = i + 1;
                        let mut j = start;
                        while rtf.get(j).is_some_and(u8::is_ascii_alphabetic) {
                            j += 1;
                        }
                        let word = std::str::from_utf8(&rtf[start..j]).unwrap_or("");
                        let num_start = j;
                        if rtf.get(j) == Some(&b'-') {
                            j += 1;
                        }
                        while rtf.get(j).is_some_and(u8::is_ascii_digit) {
                            j += 1;
                        }
                        let param: Option<i64> = std::str::from_utf8(&rtf[num_start..j])
                            .ok()
                            .and_then(|n| n.parse().ok());
                        if rtf.get(j) == Some(&b' ') {
                            j += 1;
                        }
                        i = j;
                        match word {
                            "par" | "line" | "sect" | "page" => {
                                push(&mut out, '\n', skipping, &mut skip_chars);
                            }
                            "tab" => push(&mut out, '\t', skipping, &mut skip_chars),
                            "uc" => {
                                let n = usize::try_from(param.unwrap_or(1)).unwrap_or(1);
                                if let Some(g) = groups.last_mut() {
                                    g.1 = n;
                                }
                            }
                            "u" => {
                                let code = param.unwrap_or(0);
                                let code = if code < 0 { code + 65_536 } else { code };
                                let c = u32::try_from(code)
                                    .ok()
                                    .and_then(char::from_u32)
                                    .map(|c| match c {
                                        '\u{2028}' | '\u{2029}' => '\n',
                                        c => c,
                                    })
                                    .unwrap_or('\u{fffd}');
                                push(&mut out, c, skipping, &mut skip_chars);
                                skip_chars = uc;
                            }
                            "fonttbl" | "colortbl" | "expandedcolortbl" | "stylesheet" | "info"
                            | "pict" | "header" | "footer" | "listtable" | "listoverridetable"
                            | "themedata" | "datastore" => {
                                if let Some(g) = groups.last_mut() {
                                    g.0 = true;
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => i += 2,
                }
            }
            byte => {
                push(&mut out, cp1252(byte), skipping, &mut skip_chars);
                i += 1;
            }
        }
    }
    out.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim_matches('\n')
        .to_owned()
}

/// A byte of Windows code page 1252.
fn cp1252(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match byte {
        0x80..=0x9f => HIGH[usize::from(byte - 0x80)],
        b => char::from(b),
    }
}

#[cfg(test)]
mod tests {
    use super::to_text;

    #[test]
    fn cocoa_rtf_to_text() {
        let rtf = br"{\rtf1\ansi\ansicpg1252\cocoartf2870
\cocoatextscaling0\cocoaplatform0{\fonttbl\f0\fnil\fcharset0 SomeFont;}
{\colortbl;\red255\green255\blue255;}
{\*\expandedcolortbl;;\csgray\c100000;}
\pard\pardirnatural\qc\partightenfactor0

\f0\fs148 \cf2 First line\
Caf\'e9 \'93quoted\'94 \{braces\}\
\uc0\u8220 smart\u8221  and \u-10179 \u-8704  end   \par
}";
        assert_eq!(
            to_text(rtf),
            "First line\nCaf\u{e9} \u{201c}quoted\u{201d} {braces}\n\u{201c}smart\u{201d} and \u{fffd}\u{fffd} end"
        );
    }

    #[test]
    fn skips_one_character_after_unicode_by_default() {
        assert_eq!(to_text(br"{\rtf1 A\u233?B}"), "A\u{e9}B");
        assert_eq!(to_text(br"{\rtf1 {\*\unknown hidden}shown}"), "shown");
    }
}
