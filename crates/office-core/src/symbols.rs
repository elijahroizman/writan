//! Symbol, Wingdings and Webdings: fonts whose letters are pictures. A `g` in Symbol is a γ. Office
//! files keep the letter (or its code from U+F020 on) and the font's name, so without the font the
//! text says something else. These tables give the Unicode character each letter draws.
//!
//! Wingdings and Webdings follow Unicode's own mapping, except where few fonts have the character:
//! there it's one that looks close and that most have.

/// The characters a symbol font's codes 0x20 to 0xFF draw, sixteen to a line. U+FFFD is none.
fn table(font: &str) -> Option<&'static [&'static str; 14]> {
    let is = |name: &str| font.eq_ignore_ascii_case(name);
    Some(match font.as_bytes().first()? {
        b'S' | b's' if is("Symbol") => &SYMBOL,
        b'W' | b'w' if is("Wingdings") => &WINGDINGS,
        b'W' | b'w' if is("Wingdings 2") => &WINGDINGS_2,
        b'W' | b'w' if is("Wingdings 3") => &WINGDINGS_3,
        b'W' | b'w' if is("Webdings") => &WEBDINGS,
        _ => return None,
    })
}

/// The font to draw a symbol font's characters in once they're Unicode, or `None` when `font`
/// isn't one of these fonts.
pub fn text_font(font: &str) -> Option<&'static str> {
    table(font).map(|t| if std::ptr::eq(t, &SYMBOL) { "Times New Roman" } else { "Arial" })
}

/// What `c` draws in `font`: `None` when it isn't a symbol font or has nothing for `c`.
pub fn unicode(font: &str, c: char) -> Option<char> {
    let code = match c as u32 {
        code @ 0x20..=0xFF => code,
        code @ 0xF020..=0xF0FF => code - 0xF000,
        _ => return None,
    };
    let code = code as usize - 0x20;
    table(font)?[code / 16].chars().nth(code % 16).filter(|c| *c != char::REPLACEMENT_CHARACTER)
}

/// `text` as `font` draws it, borrowed when that's how it's written.
pub fn to_unicode<'a>(font: &str, text: &'a str) -> std::borrow::Cow<'a, str> {
    if table(font).is_none() {
        return text.into();
    }
    text.chars().map(|c| unicode(font, c).unwrap_or(c)).collect::<String>().into()
}

static SYMBOL: [&str; 14] = [
    " !∀#∃%&∋()∗+,−./",
    "0123456789:;<=>?",
    "≅ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟ",
    "ΠΘΡΣΤΥςΩΞΨΖ[∴]⊥_",
    "‾αβχδεφγηιϕκλμνο",
    "πθρστυϖωξψζ{|}∼�",
    "���������������",
    "����������������",
    "€ϒ′≤⁄∞ƒ♣♦♥♠↔←↑→↓",
    "°±″≥×∝∂•÷≠≡≈…⏐⎯↵",
    "ℵℑℜ℘⊗⊕∅∩∪⊃⊇⊄⊂⊆∈∉",
    "∠∇®©™∏√⋅¬∧∨⇔⇐⇑⇒⇓",
    "◊⟨®©™∑⎛⎜⎝⎡⎢⎣⎧⎨⎩⎪",
    "�⟩∫⌠⎮⌡⎞⎟⎠⎤⎥⎦⎫⎬⎭�",
];

static WINGDINGS: [&str; 14] = [
    " ✏✂✁👓🔔📖🕯☎✆✉✉📪📫📬📭",
    "📁📂📄📄📄🗄⌛⌨🖱🖲💻🖴💾💾✇✍",
    "✍✌👌👍👎☜☞☟✋🖐☺😐☹💣☠⚐",
    "⚑✈☼💧❄✝✞✠✠✡☪☯ॐ☸♈♉",
    "♊♋♌♍♎♏♐♑♒♓&&●❍■□",
    "□❑❒◆◆◆❖◆⌧⍓⌘❀✿❝❞�",
    "⓪➀➁➂➃➄➅➆➇➈➉⓿➊➋➌➍",
    "➎➏➐➑➒➓❧❧❧❧❧❧❧❧·•",
    "▪○○○◉◎○▪□▲✦★✶✴✹✵",
    "⌖⌖◇⌑?✪✰🕐🕑🕒🕓🕔🕕🕖🕗🕘",
    "🕙🕚🕛↲↳↰↱↰↱↲↳❦❦❦❦❦",
    "❦❦❦❦❦⌫⌦◄➢▲▼←➲↑↓←",
    "→↑↓↖↗↙↘←➔↑↓↖↗↙↘⇦",
    "⇨⇧⇩⇔⇕⇖⇗⇙⇘▭▫✗✓☒☑�",
];

static WINGDINGS_2: [&str; 14] = [
    " 🖊🖋🖌🖍✄✀🕾🕽🗅🗆🗇🗈🗉🗊🗋",
    "🗌🗍📋🗑🗔🖵🖶🖷🖸🖭🖯🖱🖒🖓🖘🖙",
    "🖚🖛👈👉🖜🖝🖞🖟🖠🖡👆👇🖢🖣🖑✗",
    "✓☒☑☒☒⊗⊗⊘⊘&&&&‽🙹🙺",
    "🙻🙦🙤🙥🙧🙚🙘🙙🙛⓪①②③④⑤⑥",
    "⑦⑧⑨⑩⓿❶❷❸❹❺❻❼❽❾❿�",
    "☉🌕☽☾⸿✝🕇🕜🕝🕞🕟🕠🕡🕢🕣🕤",
    "🕥🕦🕧🙨🙩⋅·•●○○◉◎⊙⊙▪",
    "▪▪■□□□□▣▣▣▣▪▪◆◆◇",
    "◇◈◈◈◈◆◆◆◊◊◖◗⯊⯋⯀⯁",
    "⬟⯂⬣⬢⯃⯄🞡🞢🞣🞤🞥🞦🞧🞨🞩🞪",
    "🞫🞬🞭🞮🞯🞰🞱🞲🞳🞴🞵🞶🞷🞸🞹🞺",
    "🞻🞼🞽🞾🞿🟀🟂🟄🟆🟉🟊✶🟌🟎🟐🟒",
    "✹🟃🟇✯🟍🟔⯌⯍※⁂������",
];

static WINGDINGS_3: [&str; 14] = [
    " ←→↑↓↖↗↙↘←→↑↓↖↘↑",
    "↓↔↕←→↑↓↓←→←→←→←→",
    "⮐⮑⮒⮓←←⭾⭿←→↑↓⮏⮍←→",
    "⭮⭯⎋⌤⌃⌥␣⍽⇪↑←→←→←→",
    "←→←→←→←→↑↓↖↗↙↘↔↕",
    "▲▼△▽◀▶◁▷◣◢◤◥◂▸▴�",
    "▾▲▼◀▶←→↑↓←→↑↓←→↑",
    "↓←→↑↓←→↑↓←→↑↓←→↑",
    "↓←→↑↓←→←→←→←🢜🢝🢞🢟",
    "→←→←→←→↑↓←→↑↓←→↑",
    "↓←→↑↓←→↑↓←→←→←→←",
    "→←→↑↓↖↗↙↘←→↑↓↖↗↙",
    "↘←→↑↓↖↗↙↘←→↑↓←→↑",
    "↓���������������",
];

static WEBDINGS: [&str; 14] = [
    " 🕷🕸🕲🕶🏆🎖🖇🗨🗩🗰🗱🌶🎗🙾🙼",
    "_🗖🗗◀▶▲▼⏪⏩⏮⏭⏸■●🗚🗳",
    "🛠🏗🏘🏙🏚🏜🏭🏛🏠🏖🏝🛣🔍🏔👁👂",
    "🏞🏕🛤🏟🛳🕬🕫🕨🔈🎔🎕🗬🙽🗭🗪🗫",
    "⮔✔🚲□🛡📦🛱■🚑ℹ🛩🛰🟈🕴●🛥",
    "🚔🗘✕❓🛲🚇🚍⛳⊘⊖🚭🗮|🗯🗲�",
    "🚹🚺🛉🛊🚼👽🏋⛷🏂🏌🏊🏄🏍🏎🚘🗠",
    "🛢💰🏷💳👪🗡🗢🗣✯🖄🖅🖃🖆🖹🖺🖻",
    "🕵🕰🖽🖾📋🗒🗓🕮📚🗞🗟🗃🗂🖼🎭🎜",
    "🎘🎙🎧💿🎞📷🎟🎬📽📹📾📻🎚🎛📺💻",
    "🖥🖦🖧🕹🎮🕻🕼📟🖁🖀🖨🖩🖿🖪🗜🔒",
    "🔓🗝📥📤🕳🌣🌤🌥🌦☁🌨🌧🌩🌪🌬🌫",
    "🌜🌡🛋🛏🍽🍸🛎🛍Ⓟ♿🛆🖈🎓🗤🗥🗦",
    "🗧🛪🐿🐦🐟🐕🐈🙬🙮🙭🙯🗺🌍🌏🌎🕊",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_become_what_the_font_draws() {
        for t in [&SYMBOL, &WINGDINGS, &WINGDINGS_2, &WINGDINGS_3, &WEBDINGS] {
            assert!(t.iter().all(|line| line.chars().count() == 16));
        }
        assert_eq!(to_unicode("Symbol", "Dg = \u{F061}\u{F0B0}"), "Δγ = α°");
        assert_eq!(to_unicode("wingdings", "\u{F0FC}\u{A8}\u{FE}J"), "✓□☑☺");
        assert_eq!((unicode("Wingdings 2", 'R'), unicode("Webdings", 'a')), (Some('☑'), Some('✔')));
        assert_eq!((unicode("Symbol", 'é'), unicode("Symbol", '漢'), unicode("Arial", 'g')), (Some('⎡'), None, None));
        assert_eq!((text_font("Symbol"), text_font("Segoe UI Symbol")), (Some("Times New Roman"), None));
    }
}
