//! Month and day names in the languages number formats ask for (`[$-407]mmmm`), as the Unicode
//! CLDR has them. English is the default and isn't here.

/// One language's names, each list joined by `|`.
pub(super) struct Names {
    /// Windows' number for the language, without the country.
    id: u16,
    tag: &'static str,
    months: &'static str,
    short_months: &'static str,
    /// The months as they're said with a day (`5 января`), where that differs.
    with_day: &'static str,
    /// From Monday.
    days: &'static str,
    short_days: &'static str,
}

/// The language of a format's `[$-...]`: a Windows number in hex (`407`, and `FC19` for a month as
/// it's said with a day) or a tag (`de-DE`,
/// `ru-RU-x-genlower`). `None` for English and what isn't here.
pub(super) fn find(locale: &str) -> Option<(&'static Names, bool)> {
    let locale = locale.split(',').next()?.trim();
    if let Ok(n) = u32::from_str_radix(locale, 16) {
        // Above the language are the digits' and the calendar's kinds. F800 and F400 are the
        // computer's own long date and time.
        let (language, with_day) = (n as u16 & 0x3FF, n as u16 >= 0xFC00);
        return LANGUAGES.iter().find(|l| l.id == language).map(|l| (l, with_day));
    }
    let with_day = locale.to_ascii_lowercase().ends_with("-x-genlower");
    let tag = locale.split('-').next()?.to_ascii_lowercase();
    LANGUAGES.iter().find(|l| l.tag == tag).map(|l| (l, with_day))
}

fn nth(list: &'static str, i: u32) -> &'static str {
    list.split('|').nth(i as usize).unwrap_or("")
}

impl Names {
    /// Month 1 to 12.
    pub(super) fn month(&self, month: u32, short: bool, with_day: bool) -> &'static str {
        let list = match (short, with_day) {
            (true, _) => self.short_months,
            (_, true) if !self.with_day.is_empty() => self.with_day,
            _ => self.months,
        };
        nth(list, month - 1)
    }

    /// Day 1 (Monday) to 7.
    pub(super) fn day(&self, day: u32, short: bool) -> &'static str {
        nth(if short { self.short_days } else { self.days }, day - 1)
    }

    /// Whether `aaa` and `aaaa` are day names, as in East Asian formats.
    pub(super) fn has_a_days(&self) -> bool {
        matches!(self.tag, "ja" | "zh" | "ko")
    }

    /// Whether `g` and `e` are the emperor's era and its year.
    pub(super) fn has_eras(&self) -> bool {
        self.tag == "ja"
    }
}

/// The Japanese era a date is in: its letter, its name and the year in it.
pub(super) fn era(year: i32, month: u32, day: u32) -> (&'static str, &'static str, i32) {
    match (year, month, day) {
        d if d >= (2019, 5, 1) => ("R", "令和", year - 2018),
        d if d >= (1989, 1, 8) => ("H", "平成", year - 1988),
        d if d >= (1926, 12, 25) => ("S", "昭和", year - 1925),
        d if d >= (1912, 7, 30) => ("T", "大正", year - 1911),
        _ => ("M", "明治", year - 1867),
    }
}

static LANGUAGES: [Names; 23] = [
    Names {
        id: 0x01,
        tag: "ar",
        months: "يناير|فبراير|مارس|أبريل|مايو|يونيو|يوليو|أغسطس|سبتمبر|أكتوبر|نوفمبر|ديسمبر",
        short_months: "يناير|فبراير|مارس|أبريل|مايو|يونيو|يوليو|أغسطس|سبتمبر|أكتوبر|نوفمبر|ديسمبر",
        with_day: "",
        days: "الاثنين|الثلاثاء|الأربعاء|الخميس|الجمعة|السبت|الأحد",
        short_days: "الاثنين|الثلاثاء|الأربعاء|الخميس|الجمعة|السبت|الأحد",
    },
    Names {
        id: 0x05,
        tag: "cs",
        months: "leden|únor|březen|duben|květen|červen|červenec|srpen|září|říjen|listopad|prosinec",
        short_months: "led|úno|bře|dub|kvě|čvn|čvc|srp|zář|říj|lis|pro",
        with_day: "ledna|února|března|dubna|května|června|července|srpna|září|října|listopadu|prosince",
        days: "pondělí|úterý|středa|čtvrtek|pátek|sobota|neděle",
        short_days: "po|út|st|čt|pá|so|ne",
    },
    Names {
        id: 0x06,
        tag: "da",
        months: "januar|februar|marts|april|maj|juni|juli|august|september|oktober|november|december",
        short_months: "jan.|feb.|mar.|apr.|maj|jun.|jul.|aug.|sep.|okt.|nov.|dec.",
        with_day: "",
        days: "mandag|tirsdag|onsdag|torsdag|fredag|lørdag|søndag",
        short_days: "man.|tirs.|ons.|tors.|fre.|lør.|søn.",
    },
    Names {
        id: 0x07,
        tag: "de",
        months: "Januar|Februar|März|April|Mai|Juni|Juli|August|September|Oktober|November|Dezember",
        short_months: "Jan|Feb|Mär|Apr|Mai|Jun|Jul|Aug|Sep|Okt|Nov|Dez",
        with_day: "",
        days: "Montag|Dienstag|Mittwoch|Donnerstag|Freitag|Samstag|Sonntag",
        short_days: "Mo|Di|Mi|Do|Fr|Sa|So",
    },
    Names {
        id: 0x08,
        tag: "el",
        months: "Ιανουάριος|Φεβρουάριος|Μάρτιος|Απρίλιος|Μάιος|Ιούνιος|Ιούλιος|Αύγουστος|Σεπτέμβριος|Οκτώβριος|Νοέμβριος|Δεκέμβριος",
        short_months: "Ιαν|Φεβ|Μάρ|Απρ|Μάι|Ιούν|Ιούλ|Αύγ|Σεπ|Οκτ|Νοέ|Δεκ",
        with_day: "Ιανουαρίου|Φεβρουαρίου|Μαρτίου|Απριλίου|Μαΐου|Ιουνίου|Ιουλίου|Αυγούστου|Σεπτεμβρίου|Οκτωβρίου|Νοεμβρίου|Δεκεμβρίου",
        days: "Δευτέρα|Τρίτη|Τετάρτη|Πέμπτη|Παρασκευή|Σάββατο|Κυριακή",
        short_days: "Δευ|Τρί|Τετ|Πέμ|Παρ|Σάβ|Κυρ",
    },
    Names {
        id: 0x0A,
        tag: "es",
        months: "enero|febrero|marzo|abril|mayo|junio|julio|agosto|septiembre|octubre|noviembre|diciembre",
        short_months: "ene|feb|mar|abr|may|jun|jul|ago|sept|oct|nov|dic",
        with_day: "",
        days: "lunes|martes|miércoles|jueves|viernes|sábado|domingo",
        short_days: "lun|mar|mié|jue|vie|sáb|dom",
    },
    Names {
        id: 0x0B,
        tag: "fi",
        months: "tammikuu|helmikuu|maaliskuu|huhtikuu|toukokuu|kesäkuu|heinäkuu|elokuu|syyskuu|lokakuu|marraskuu|joulukuu",
        short_months: "tammi|helmi|maalis|huhti|touko|kesä|heinä|elo|syys|loka|marras|joulu",
        with_day: "",
        days: "maanantai|tiistai|keskiviikko|torstai|perjantai|lauantai|sunnuntai",
        short_days: "ma|ti|ke|to|pe|la|su",
    },
    Names {
        id: 0x0C,
        tag: "fr",
        months: "janvier|février|mars|avril|mai|juin|juillet|août|septembre|octobre|novembre|décembre",
        short_months: "janv.|févr.|mars|avr.|mai|juin|juil.|août|sept.|oct.|nov.|déc.",
        with_day: "",
        days: "lundi|mardi|mercredi|jeudi|vendredi|samedi|dimanche",
        short_days: "lun.|mar.|mer.|jeu.|ven.|sam.|dim.",
    },
    Names {
        id: 0x0D,
        tag: "he",
        months: "ינואר|פברואר|מרץ|אפריל|מאי|יוני|יולי|אוגוסט|ספטמבר|אוקטובר|נובמבר|דצמבר",
        short_months: "ינו׳|פבר׳|מרץ|אפר׳|מאי|יוני|יולי|אוג׳|ספט׳|אוק׳|נוב׳|דצמ׳",
        with_day: "",
        days: "יום שני|יום שלישי|יום רביעי|יום חמישי|יום שישי|יום שבת|יום ראשון",
        short_days: "יום ב׳|יום ג׳|יום ד׳|יום ה׳|יום ו׳|שבת|יום א׳",
    },
    Names {
        id: 0x0E,
        tag: "hu",
        months: "január|február|március|április|május|június|július|augusztus|szeptember|október|november|december",
        short_months: "jan.|febr.|márc.|ápr.|máj.|jún.|júl.|aug.|szept.|okt.|nov.|dec.",
        with_day: "",
        days: "hétfő|kedd|szerda|csütörtök|péntek|szombat|vasárnap",
        short_days: "H|K|Sze|Cs|P|Szo|V",
    },
    Names {
        id: 0x10,
        tag: "it",
        months: "gennaio|febbraio|marzo|aprile|maggio|giugno|luglio|agosto|settembre|ottobre|novembre|dicembre",
        short_months: "gen|feb|mar|apr|mag|giu|lug|ago|set|ott|nov|dic",
        with_day: "",
        days: "lunedì|martedì|mercoledì|giovedì|venerdì|sabato|domenica",
        short_days: "lun|mar|mer|gio|ven|sab|dom",
    },
    Names {
        id: 0x11,
        tag: "ja",
        months: "1月|2月|3月|4月|5月|6月|7月|8月|9月|10月|11月|12月",
        short_months: "1月|2月|3月|4月|5月|6月|7月|8月|9月|10月|11月|12月",
        with_day: "",
        days: "月曜日|火曜日|水曜日|木曜日|金曜日|土曜日|日曜日",
        short_days: "月|火|水|木|金|土|日",
    },
    Names {
        id: 0x12,
        tag: "ko",
        months: "1월|2월|3월|4월|5월|6월|7월|8월|9월|10월|11월|12월",
        short_months: "1월|2월|3월|4월|5월|6월|7월|8월|9월|10월|11월|12월",
        with_day: "",
        days: "월요일|화요일|수요일|목요일|금요일|토요일|일요일",
        short_days: "월|화|수|목|금|토|일",
    },
    Names {
        id: 0x13,
        tag: "nl",
        months: "januari|februari|maart|april|mei|juni|juli|augustus|september|oktober|november|december",
        short_months: "jan|feb|mrt|apr|mei|jun|jul|aug|sep|okt|nov|dec",
        with_day: "",
        days: "maandag|dinsdag|woensdag|donderdag|vrijdag|zaterdag|zondag",
        short_days: "ma|di|wo|do|vr|za|zo",
    },
    Names {
        id: 0x14,
        tag: "nb",
        months: "januar|februar|mars|april|mai|juni|juli|august|september|oktober|november|desember",
        short_months: "jan|feb|mar|apr|mai|jun|jul|aug|sep|okt|nov|des",
        with_day: "",
        days: "mandag|tirsdag|onsdag|torsdag|fredag|lørdag|søndag",
        short_days: "man.|tir.|ons.|tor.|fre.|lør.|søn.",
    },
    Names {
        id: 0x15,
        tag: "pl",
        months: "styczeń|luty|marzec|kwiecień|maj|czerwiec|lipiec|sierpień|wrzesień|październik|listopad|grudzień",
        short_months: "sty|lut|mar|kwi|maj|cze|lip|sie|wrz|paź|lis|gru",
        with_day: "stycznia|lutego|marca|kwietnia|maja|czerwca|lipca|sierpnia|września|października|listopada|grudnia",
        days: "poniedziałek|wtorek|środa|czwartek|piątek|sobota|niedziela",
        short_days: "pon.|wt.|śr.|czw.|pt.|sob.|niedz.",
    },
    Names {
        id: 0x16,
        tag: "pt",
        months: "janeiro|fevereiro|março|abril|maio|junho|julho|agosto|setembro|outubro|novembro|dezembro",
        short_months: "jan.|fev.|mar.|abr.|mai.|jun.|jul.|ago.|set.|out.|nov.|dez.",
        with_day: "",
        days: "segunda-feira|terça-feira|quarta-feira|quinta-feira|sexta-feira|sábado|domingo",
        short_days: "seg.|ter.|qua.|qui.|sex.|sáb.|dom.",
    },
    Names {
        id: 0x18,
        tag: "ro",
        months: "ianuarie|februarie|martie|aprilie|mai|iunie|iulie|august|septembrie|octombrie|noiembrie|decembrie",
        short_months: "ian.|feb.|mar.|apr.|mai|iun.|iul.|aug.|sept.|oct.|nov.|dec.",
        with_day: "",
        days: "luni|marți|miercuri|joi|vineri|sâmbătă|duminică",
        short_days: "lun.|mar.|mie.|joi|vin.|sâm.|dum.",
    },
    Names {
        id: 0x19,
        tag: "ru",
        months: "Январь|Февраль|Март|Апрель|Май|Июнь|Июль|Август|Сентябрь|Октябрь|Ноябрь|Декабрь",
        short_months: "янв.|февр.|март|апр.|май|июнь|июль|авг.|сент.|окт.|нояб.|дек.",
        with_day: "января|февраля|марта|апреля|мая|июня|июля|августа|сентября|октября|ноября|декабря",
        days: "понедельник|вторник|среда|четверг|пятница|суббота|воскресенье",
        short_days: "пн|вт|ср|чт|пт|сб|вс",
    },
    Names {
        id: 0x1D,
        tag: "sv",
        months: "januari|februari|mars|april|maj|juni|juli|augusti|september|oktober|november|december",
        short_months: "jan.|feb.|mars|apr.|maj|juni|juli|aug.|sep.|okt.|nov.|dec.",
        with_day: "",
        days: "måndag|tisdag|onsdag|torsdag|fredag|lördag|söndag",
        short_days: "mån|tis|ons|tors|fre|lör|sön",
    },
    Names {
        id: 0x1F,
        tag: "tr",
        months: "Ocak|Şubat|Mart|Nisan|Mayıs|Haziran|Temmuz|Ağustos|Eylül|Ekim|Kasım|Aralık",
        short_months: "Oca|Şub|Mar|Nis|May|Haz|Tem|Ağu|Eyl|Eki|Kas|Ara",
        with_day: "",
        days: "Pazartesi|Salı|Çarşamba|Perşembe|Cuma|Cumartesi|Pazar",
        short_days: "Pzt|Sal|Çar|Per|Cum|Cmt|Paz",
    },
    Names {
        id: 0x22,
        tag: "uk",
        months: "січень|лютий|березень|квітень|травень|червень|липень|серпень|вересень|жовтень|листопад|грудень",
        short_months: "січ.|лют.|бер.|квіт.|трав.|черв.|лип.|серп.|вер.|жовт.|лист.|груд.",
        with_day: "січня|лютого|березня|квітня|травня|червня|липня|серпня|вересня|жовтня|листопада|грудня",
        days: "понеділок|вівторок|середа|четвер|пʼятниця|субота|неділя",
        short_days: "пн|вт|ср|чт|пт|сб|нд",
    },
    Names {
        id: 0x04,
        tag: "zh",
        months: "一月|二月|三月|四月|五月|六月|七月|八月|九月|十月|十一月|十二月",
        short_months: "1月|2月|3月|4月|5月|6月|7月|8月|9月|10月|11月|12月",
        with_day: "",
        days: "星期一|星期二|星期三|星期四|星期五|星期六|星期日",
        short_days: "周一|周二|周三|周四|周五|周六|周日",
    },
];
