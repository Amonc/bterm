//! `bterm demo`: a sample that shows at a glance whether the font is in use.

use std::io::{self, Write};

use bterm_core::{encode, str_width, Widths};

use crate::font;
use crate::syswidth::{system_flavour, ActiveWidths, WidthPolicy};

const SAMPLE: &[&str] = &[
    "আমার সোনার বাংলা, আমি তোমায় ভালোবাসি।",
    "চিরদিন তোমার আকাশ, তোমার বাতাস, আমার প্রাণে বাজায় বাঁশি॥",
    "বিশ্ববিদ্যালয়ের ছাত্রছাত্রীরা স্বাধীনতা ও মুক্তিযুদ্ধের ইতিহাস পড়ছে।",
];

const CONJUNCTS: &str = "ক্ষ জ্ঞ ঞ্চ ঙ্গ ন্ত্র স্ত্রী ষ্ণ হ্ম শ্রু দ্ধ ল্প র্ক র্ত্য চাঁদ হৃদয় ঐক্য র\u{200D}্যাব অ্যাপ ১২৩৪৫";

const TABLE: &[(&str, &str, &str)] = &[
    ("ফাইল", "আকার", "পরিবর্তিত"),
    ("প্রকল্প.txt", "১২ কিবা", "গতকাল"),
    ("নথিপত্র/", "—", "৩ দিন আগে"),
    ("হিসাব-২০২৬.xlsx", "৪.৫ মেবা", "আজ সকাল"),
    ("README.md", "2 KB", "just now"),
];

pub fn print(widths: &ActiveWidths) -> io::Result<()> {
    let out = io::stdout();
    let mut out = out.lock();
    let model = match widths.policy() {
        WidthPolicy::System => format!("system ({})", system_flavour().name()),
        WidthPolicy::Fixed(m) => m.name().to_string(),
    };

    writeln!(out)?;
    writeln!(out, "  \x1b[1mbTerm demo\x1b[0m   width model: {model}")?;
    writeln!(out)?;
    writeln!(out, "  \x1b[2mWithout bTerm (your terminal shaping Unicode on its own):\x1b[0m")?;
    for line in SAMPLE {
        writeln!(out, "    {line}")?;
    }
    writeln!(out)?;
    writeln!(out, "  \x1b[2mWith bTerm (pre-shaped glyphs, one per cell):\x1b[0m")?;
    for line in SAMPLE {
        writeln!(out, "    {}", encode(line, widths))?;
    }
    writeln!(out, "    {}", encode(CONJUNCTS, widths))?;
    writeln!(out)?;
    writeln!(out, "  \x1b[2mStyles and alignment:\x1b[0m")?;
    writeln!(
        out,
        "    \x1b[1m{}\x1b[0m  \x1b[4m{}\x1b[0m  \x1b[7m{}\x1b[0m  \x1b[32m{}\x1b[0m\x1b[33m{}\x1b[0m",
        encode("গাঢ় লেখা", widths),
        encode("নিম্নরেখা", widths),
        encode("উল্টো রং", widths),
        encode("সবুজ", widths),
        encode("হলুদ", widths),
    )?;
    writeln!(out)?;
    table(&mut out, widths)?;
    writeln!(out)?;

    match font::status() {
        font::Status::Current(_) => writeln!(
            out,
            "  The font is installed. If the \"with bTerm\" lines show boxes or question marks,\n  your terminal is not using it yet: restart the terminal, or set \"{}\"\n  as its fallback (non-ASCII) font.",
            font::FAMILY
        )?,
        font::Status::Stale { .. } => writeln!(
            out,
            "  \x1b[33mThe installed font belongs to another bTerm version.\x1b[0m Run: bterm font install"
        )?,
        font::Status::Missing => writeln!(
            out,
            "  \x1b[33mThe font is not installed, so the \"with bTerm\" lines are boxes.\x1b[0m Run: bterm font install"
        )?,
    }
    writeln!(out)?;
    Ok(())
}

/// A box-drawn table: the right-hand border only lines up if every Bangla
/// cluster occupies exactly the cells the width model promised.
fn table(out: &mut impl Write, widths: &ActiveWidths) -> io::Result<()> {
    let w = |s: &str| str_width(widths, s);
    let cols = [
        TABLE.iter().map(|r| w(r.0)).max().unwrap_or(0),
        TABLE.iter().map(|r| w(r.1)).max().unwrap_or(0),
        TABLE.iter().map(|r| w(r.2)).max().unwrap_or(0),
    ];
    let rule = |l: &str, m: &str, r: &str| {
        format!("    {l}{}{m}{}{m}{}{r}", "─".repeat(cols[0] + 2), "─".repeat(cols[1] + 2), "─".repeat(cols[2] + 2))
    };
    let cell = |s: &str, width: usize| format!(" {}{} ", encode(s, widths), " ".repeat(width - w(s)));
    writeln!(out, "{}", rule("┌", "┬", "┐"))?;
    for (i, row) in TABLE.iter().enumerate() {
        writeln!(out, "    │{}│{}│{}│", cell(row.0, cols[0]), cell(row.1, cols[1]), cell(row.2, cols[2]))?;
        if i == 0 {
            writeln!(out, "{}", rule("├", "┼", "┤"))?;
        }
    }
    writeln!(out, "{}", rule("└", "┴", "┘"))?;
    Ok(())
}

#[allow(dead_code)]
fn _assert_widths_is_object_safe(_: &dyn Widths) {}
