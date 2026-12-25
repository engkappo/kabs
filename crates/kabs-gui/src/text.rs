//! Right-to-left text. egui shapes each run of glyphs correctly but lays runs
//! out left to right, so the Unicode bidirectional ordering is done here.

use unicode_bidi::{BidiInfo, Level};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// Letters of a right-to-left script, with their marks.
    Letters,
    /// Arabic-Indic digits: written left to right, though their script is not.
    Digits,
    Other,
}

fn kind(c: char) -> Kind {
    match c {
        '\u{660}'..='\u{669}' | '\u{6F0}'..='\u{6F9}' => Kind::Digits,
        '\u{60C}' | '\u{61B}' | '\u{61F}' | '\u{66A}'..='\u{66C}' | '\u{6D4}' => Kind::Other,
        '\u{590}'..='\u{8FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}' => Kind::Letters,
        _ => Kind::Other,
    }
}

fn mirrored(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        other => other,
    }
}

/// Append the pieces of a right-to-left run, rightmost last.
fn push_reversed(run: &str, pieces: &mut Vec<String>) {
    let mut tokens: Vec<(Kind, String)> = Vec::new();
    for c in run.chars() {
        match tokens.last_mut() {
            Some((k, token)) if *k == kind(c) => token.push(c),
            _ => tokens.push((kind(c), c.to_string())),
        }
    }
    for (kind, token) in tokens.into_iter().rev() {
        pieces.push(match kind {
            // The shaper puts these in the right order itself.
            Kind::Letters => token,
            // The shaper will turn these round, so turn them first.
            Kind::Digits => token.chars().rev().collect(),
            Kind::Other => token.chars().rev().map(mirrored).collect(),
        });
    }
}

/// Split `text` into pieces in left-to-right display order. Each piece must be
/// shaped on its own.
///
/// In a left-to-right interface every line reads from the left, as file names
/// do in Explorer. In a right-to-left one the first letter decides.
pub fn visual_pieces(text: &str, interface_rtl: bool) -> Vec<String> {
    let needs_work = text.chars().any(|c| kind(c) != Kind::Other);
    if !needs_work {
        return vec![text.to_string()];
    }
    let base = (!interface_rtl).then(Level::ltr);
    let info = BidiInfo::new(text, base);
    let mut pieces = Vec::new();
    for paragraph in &info.paragraphs {
        let (levels, runs) = info.visual_runs(paragraph, paragraph.range.clone());
        for run in runs {
            let part = &text[run.clone()];
            if levels[run.start].is_rtl() {
                push_reversed(part, &mut pieces);
            } else {
                pieces.push(part.to_string());
            }
        }
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::visual_pieces;

    fn shown(text: &str, rtl: bool) -> String {
        visual_pieces(text, rtl).concat()
    }

    #[test]
    fn leaves_left_to_right_text_alone() {
        assert_eq!(
            visual_pieces("Extract (3) files", false),
            ["Extract (3) files"]
        );
    }

    #[test]
    fn puts_arabic_words_right_to_left() {
        assert_eq!(visual_pieces("فك الكل", true), ["الكل", " ", "فك"]);
    }

    #[test]
    fn keeps_numbers_and_latin_readable_inside_arabic() {
        assert_eq!(shown("فك المحدد (12)", true), "(12) المحدد فك");
        assert_eq!(shown("ملف backup.kabs", true), "backup.kabs ملف");
    }

    #[test]
    fn file_names_keep_their_extension_on_the_right_in_english() {
        assert_eq!(shown("ملاحظات الإنتاج.txt", false), "الإنتاج ملاحظات.txt");
        assert_eq!(shown("تقارير المصنع/", false), "المصنع تقارير/");
        assert_eq!(shown("notes-ملاحظات.txt", false), "notes-ملاحظات.txt");
    }
}
