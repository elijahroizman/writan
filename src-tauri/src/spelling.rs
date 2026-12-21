//! Spelling for the documents Writan draws itself (Word documents and presentations), whose
//! text the web view never sees: the page asks which words are misspelled, what to suggest, and
//! to learn a word. Each system's own checker, in the language the user has set:
//! NSSpellChecker on a Mac (with the words learned in other apps), the Windows spell checker,
//! and the Hunspell dictionaries installed on Linux (learned words kept in Writan's data folder).

use tauri::{AppHandle, Runtime};

/// The words in `words` that are misspelled.
#[tauri::command]
pub async fn spell_check<R: Runtime>(
    app: AppHandle<R>,
    words: Vec<String>,
) -> Result<Vec<String>, String> {
    if words.is_empty() {
        return Ok(Vec::new());
    }
    #[cfg(target_os = "macos")]
    {
        mac::check_all(app, words).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        run(app, move |s| s.misspelled(&words)).await
    }
}

/// Corrections for a misspelled word, best first.
#[tauri::command]
pub async fn spell_suggest<R: Runtime>(
    app: AppHandle<R>,
    word: String,
) -> Result<Vec<String>, String> {
    run(app, move |s| s.suggest(&word)).await
}

/// Adds a word to the user's dictionary.
#[tauri::command]
pub async fn spell_learn<R: Runtime>(app: AppHandle<R>, word: String) -> Result<(), String> {
    run(app, move |s| s.learn(&word)).await
}

/// Whether a checker for `language` (`en-US`, `he_IL`) can judge `word`. Windows' and Hunspell's
/// checkers know one language, and would call every word in another alphabet wrong: words in the
/// Hebrew or Arabic alphabet go only to a checker for a language written in it.
#[cfg(any(windows, target_os = "linux"))]
fn can_judge(language: &str, word: &str) -> bool {
    let lang = language.split(['-', '_']).next().unwrap_or("");
    let has = |ranges: &[std::ops::RangeInclusive<u32>]| {
        word.chars()
            .any(|c| ranges.iter().any(|r| r.contains(&(c as u32))))
    };
    if has(&[0x0590..=0x05FF, 0xFB1D..=0xFB4F]) {
        return lang.eq_ignore_ascii_case("he")
            || lang.eq_ignore_ascii_case("iw")
            || lang.eq_ignore_ascii_case("yi");
    }
    if has(&[
        0x0600..=0x06FF,
        0x0750..=0x077F,
        0x08A0..=0x08FF,
        0xFB50..=0xFDFF,
        0xFE70..=0xFEFF,
    ]) {
        return ["ar", "fa", "ur", "ps", "ug", "ku", "ckb", "sd"]
            .iter()
            .any(|code| lang.eq_ignore_ascii_case(code));
    }
    true
}

#[cfg(not(windows))]
trait Speller {
    #[cfg(not(target_os = "macos"))]
    fn misspelled(&mut self, words: &[String]) -> Vec<String>;
    fn suggest(&mut self, word: &str) -> Vec<String>;
    fn learn(&mut self, word: &str);
}

/// Limit the work per macOS main-thread dispatch and Windows COM call.
#[cfg(any(target_os = "macos", windows, test))]
const BATCH_WORDS: usize = 128;

/// A batch of words packed into a single newline-delimited string with UTF-16 `(start, end, idx)`
/// spans, plus indices of any words containing whitespace that must be checked individually.
#[cfg(any(target_os = "macos", windows, test))]
#[derive(Debug, PartialEq, Eq)]
struct PackedBatch {
    text: String,
    spans: Vec<(usize, usize, usize)>,
    total_utf16: usize,
    fallback: Vec<usize>,
}

#[cfg(any(target_os = "macos", windows, test))]
fn pack_word_batch(words: &[String], include: impl Fn(&str) -> bool) -> PackedBatch {
    let mut text = String::new();
    let mut spans = Vec::with_capacity(words.len());
    let mut fallback = Vec::new();
    let mut utf16 = 0usize;

    for (idx, word) in words.iter().enumerate() {
        if word.is_empty() || !include(word) {
            continue;
        }
        if word.chars().any(char::is_whitespace) {
            fallback.push(idx);
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
            utf16 += 1;
        }
        let start = utf16;
        text.push_str(word);
        utf16 += word.encode_utf16().count();
        spans.push((start, utf16, idx));
    }

    PackedBatch {
        text,
        spans,
        total_utf16: utf16,
        fallback,
    }
}

/// Finds the span index in `spans` covering UTF-16 offset `location`, if any.
#[cfg(any(target_os = "macos", windows, test))]
fn find_span_at(spans: &[(usize, usize, usize)], location: usize) -> Option<usize> {
    let pos = spans.partition_point(|&(start, _, _)| start <= location);
    let idx = pos.checked_sub(1)?;
    let (start, end, _) = spans[idx];
    (location >= start && location < end).then_some(idx)
}

// ---- macOS: NSSpellChecker on the main thread.

#[cfg(target_os = "macos")]
async fn run<R: Runtime, T: Send + Default + 'static>(
    app: AppHandle<R>,
    f: impl FnOnce(&mut dyn Speller) -> T + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let out = objc2::rc::autoreleasepool(|_| f(&mut mac::Mac));
        let _ = tx.send(out);
    })
    .map_err(|e| e.to_string())?;
    Ok(rx.await.unwrap_or_default())
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::{NSInteger, NSNotFound, NSRange, NSString};
    use tauri::{AppHandle, Runtime};

    use super::{find_span_at, pack_word_batch, BATCH_WORDS};

    pub struct Mac;

    pub async fn check_all<R: Runtime>(
        app: AppHandle<R>,
        words: Vec<String>,
    ) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for chunk in words.chunks(BATCH_WORDS) {
            let chunk_vec = chunk.to_vec();
            let (tx, rx) = tokio::sync::oneshot::channel();
            app.run_on_main_thread(move || {
                let bad = objc2::rc::autoreleasepool(|_| check_chunk(&chunk_vec));
                let _ = tx.send(bad);
            })
            .map_err(|e| e.to_string())?;
            out.extend(rx.await.unwrap_or_default());
        }
        Ok(out)
    }

    fn check_chunk(words: &[String]) -> Vec<String> {
        let checker = NSSpellChecker::sharedSpellChecker();
        let batch = pack_word_batch(words, |_| true);
        let mut flagged = vec![false; words.len()];

        if !batch.text.is_empty() {
            let ns_text = NSString::from_str(&batch.text);
            let mut offset = 0usize;
            while offset < batch.total_utf16 {
                let range = unsafe {
                    checker
                        .checkSpellingOfString_startingAt_language_wrap_inSpellDocumentWithTag_wordCount(
                            &ns_text,
                            offset as NSInteger,
                            None,
                            false,
                            0,
                            std::ptr::null_mut(),
                        )
                };
                if range.location == NSNotFound as usize
                    || range.length == 0
                    || range.location < offset
                {
                    break;
                }
                if let Some(span_idx) = find_span_at(&batch.spans, range.location) {
                    let (_, end, orig_idx) = batch.spans[span_idx];
                    flagged[orig_idx] = true;
                    offset = end.saturating_add(1);
                } else {
                    offset = range.location.saturating_add(range.length.max(1));
                }
            }
        }

        for idx in batch.fallback {
            let range =
                checker.checkSpellingOfString_startingAt(&NSString::from_str(&words[idx]), 0);
            if range.location != NSNotFound as usize && range.length > 0 {
                flagged[idx] = true;
            }
        }

        words
            .iter()
            .enumerate()
            .filter(|&(i, _)| flagged[i])
            .map(|(_, w)| w.clone())
            .collect()
    }

    impl super::Speller for Mac {
        fn suggest(&mut self, word: &str) -> Vec<String> {
            let checker = NSSpellChecker::sharedSpellChecker();
            let text = NSString::from_str(word);
            let range = NSRange::new(0, text.length());
            checker
                .guessesForWordRange_inString_language_inSpellDocumentWithTag(range, &text, None, 0)
                .map(|guesses| guesses.iter().map(|g| g.to_string()).collect())
                .unwrap_or_default()
        }

        fn learn(&mut self, word: &str) {
            NSSpellChecker::sharedSpellChecker().learnWord(&NSString::from_str(word));
        }
    }
}

// ---- Windows: persistent dedicated MTA worker holding a cached ISpellChecker.

#[cfg(windows)]
async fn run<R: Runtime, T: Send + Default + 'static>(
    _app: AppHandle<R>,
    f: impl FnOnce(&mut win::WinSession) -> T + Send + 'static,
) -> Result<T, String> {
    win::dispatch(f).await
}

/// Ordered BCP-47 language tags to try with Windows' `ISpellCheckerFactory`.
///
/// Considers the user's Windows Preferred languages (`User Profile\Languages`), preferred UI
/// languages, and regional format (`GetUserDefaultLocaleName`). When a non-US English variant
/// such as `en-AU` has no installed Windows spelling dictionary, tries `en-GB` before falling
/// back to `en-US` so Commonwealth spellings (`liveability`, `urbanisation`, `neighbourhoods`)
/// aren't needlessly checked against US English.
#[cfg(any(windows, test))]
fn windows_language_candidates(
    profile: &[String],
    ui: &[String],
    locale: Option<&str>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |tag: &str| {
        let trimmed = tag.trim();
        if trimmed.is_empty() {
            return;
        }
        if !out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(trimmed))
        {
            out.push(trimmed.to_string());
        }
    };
    let mut push_with_english_fallback = |tag: &str| {
        let trimmed = tag.trim();
        push(trimmed);
        let lower = trimmed.to_ascii_lowercase();
        if let Some(region) = lower.strip_prefix("en-") {
            if region != "us" && region != "gb" {
                push("en-GB");
            }
            // An English user's next choice is still English, not their next language.
            push("en-US");
        }
    };

    let primary_profile_is_us = profile
        .first()
        .is_some_and(|first| first.trim().eq_ignore_ascii_case("en-US"));

    if let Some(loc) = locale {
        // OEM Windows installs outside the US often leave Preferred languages at en-US while
        // Regional format is en-AU or en-GB; honor the regional format first in that case.
        if profile.is_empty() || primary_profile_is_us {
            push_with_english_fallback(loc);
        }
    }
    for tag in profile {
        push_with_english_fallback(tag);
    }
    for tag in ui {
        push_with_english_fallback(tag);
    }
    if let Some(loc) = locale {
        push_with_english_fallback(loc);
    }
    push("en-US");
    out
}

#[cfg(windows)]
mod win {
    use super::{find_span_at, pack_word_batch, BATCH_WORDS};
    use std::sync::{mpsc, Mutex};
    use std::time::{Duration, Instant};

    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::S_FALSE;
    use windows::Win32::Globalization::{
        GetUserDefaultLocaleName, GetUserPreferredUILanguages, ISpellChecker, ISpellCheckerFactory,
        SpellCheckerFactory, CORRECTIVE_ACTION_DELETE, MUI_LANGUAGE_NAME,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };

    /// How often the persistent worker checks whether Windows language preferences changed.
    const LANG_REFRESH_INTERVAL: Duration = Duration::from_secs(30);

    type Job = Box<dyn FnOnce(&mut WinSession) + Send + 'static>;
    static WORKER: Mutex<Option<mpsc::Sender<Job>>> = Mutex::new(None);

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    fn spawn_worker() -> Result<mpsc::Sender<Job>, String> {
        let (tx, rx) = mpsc::channel::<Job>();
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        std::thread::Builder::new()
            .name("writan-spell-win".into())
            .spawn(move || {
                let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                if hr.is_err() {
                    let _ = init_tx.send(Err(format!("CoInitializeEx failed: {hr:?}")));
                    return;
                }
                let _com = ComGuard(true);
                let _ = init_tx.send(Ok(()));
                let mut session = WinSession::new();
                while let Ok(job) = rx.recv() {
                    job(&mut session);
                }
            })
            .map_err(|e| format!("failed to spawn Windows spellcheck worker: {e}"))?;
        init_rx
            .recv()
            .map_err(|_| "Windows spellcheck worker exited during COM init".to_string())??;
        Ok(tx)
    }

    fn send_job(job: Job) -> Result<(), String> {
        let mut guard = WORKER.lock().unwrap_or_else(|e| e.into_inner());
        let mut pending = Some(job);
        for _ in 0..2 {
            if guard.is_none() {
                *guard = Some(spawn_worker()?);
            }
            let tx = guard.as_ref().expect("worker sender initialized");
            match tx.send(pending.take().expect("job present")) {
                Ok(()) => return Ok(()),
                Err(mpsc::SendError(returned)) => {
                    *guard = None;
                    pending = Some(returned);
                }
            }
        }
        Err("Windows spellcheck worker stopped".to_string())
    }

    pub async fn dispatch<T: Send + Default + 'static>(
        f: impl FnOnce(&mut WinSession) -> T + Send + 'static,
    ) -> Result<T, String> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        send_job(Box::new(move |session| {
            let _ = tx.send(f(session));
        }))?;
        Ok(rx.await.unwrap_or_default())
    }

    /// Persistent worker-owned spellchecker instance, recreated only on language change or COM error.
    pub struct WinSession {
        cached: Option<Win>,
        last_lang_check: Instant,
    }

    impl WinSession {
        fn new() -> Self {
            Self {
                cached: None,
                last_lang_check: Instant::now(),
            }
        }

        fn ensure_checker(&mut self) -> Option<&mut Win> {
            if self.cached.is_none() {
                self.last_lang_check = Instant::now();
                self.cached = Win::new();
            } else if self.last_lang_check.elapsed() >= LANG_REFRESH_INTERVAL {
                self.last_lang_check = Instant::now();
                let candidates = current_language_candidates();
                if self
                    .cached
                    .as_ref()
                    .is_some_and(|w| w.candidates != candidates)
                {
                    self.cached = Win::new_with_candidates(candidates);
                }
            }
            self.cached.as_mut()
        }

        fn recreate(&mut self) -> Option<&mut Win> {
            self.last_lang_check = Instant::now();
            self.cached = Win::new();
            self.cached.as_mut()
        }

        pub fn misspelled(&mut self, words: &[String]) -> Vec<String> {
            if self.ensure_checker().is_none() {
                return Vec::new();
            }
            let mut out = Vec::new();
            for chunk in words.chunks(BATCH_WORDS) {
                let Some(checker) = self.cached.as_mut() else {
                    break;
                };
                match checker.check_chunk(chunk) {
                    Ok(flags) => out.extend(
                        chunk
                            .iter()
                            .zip(flags)
                            .filter(|(_, bad)| *bad)
                            .map(|(word, _)| word.clone()),
                    ),
                    Err(_) => {
                        // A provider can reject the whole string. Retry this chunk word by
                        // word so one bad input cannot discard the other results.
                        let Some(checker) = self.recreate() else {
                            break;
                        };
                        for word in chunk {
                            if checker.check_word(word).unwrap_or(false) {
                                out.push(word.clone());
                            }
                        }
                    }
                }
            }
            out
        }

        pub fn suggest(&mut self, word: &str) -> Vec<String> {
            let res = match self.ensure_checker() {
                Some(w) => w.suggest_word(word),
                None => return Vec::new(),
            };
            match res {
                Ok(out) => out,
                Err(_) => self
                    .recreate()
                    .and_then(|w| w.suggest_word(word).ok())
                    .unwrap_or_default(),
            }
        }

        pub fn learn(&mut self, word: &str) {
            let res = match self.ensure_checker() {
                Some(w) => w.learn_word(word),
                None => return,
            };
            if res.is_err() {
                if let Some(w) = self.recreate() {
                    let _ = w.learn_word(word);
                }
            }
        }
    }

    struct Win {
        checker: ISpellChecker,
        lang: String,
        candidates: Vec<String>,
        /// Reusable NUL-terminated UTF-16 buffer to avoid per-word HSTRING allocations.
        utf16: Vec<u16>,
    }

    fn user_profile_languages() -> Vec<String> {
        windows_registry::CURRENT_USER
            .open(r"Control Panel\International\User Profile")
            .and_then(|key| key.get_multi_string("Languages"))
            .unwrap_or_default()
    }

    fn user_preferred_ui_languages() -> Vec<String> {
        unsafe {
            let mut count = 0u32;
            let mut len = 0u32;
            if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut len).is_err()
                || len == 0
            {
                return Vec::new();
            }
            let mut buf = vec![0u16; len as usize];
            if GetUserPreferredUILanguages(
                MUI_LANGUAGE_NAME,
                &mut count,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
            )
            .is_err()
            {
                return Vec::new();
            }
            let used = (len as usize).min(buf.len());
            buf[..used]
                .split(|&c| c == 0)
                .filter(|s| !s.is_empty())
                .map(String::from_utf16_lossy)
                .collect()
        }
    }

    fn current_language_candidates() -> Vec<String> {
        let locale = unsafe {
            let mut name = [0u16; 85];
            let n = GetUserDefaultLocaleName(&mut name);
            if n > 1 {
                Some(String::from_utf16_lossy(&name[..n as usize - 1]))
            } else {
                None
            }
        };
        let profile = user_profile_languages();
        let ui = user_preferred_ui_languages();
        super::windows_language_candidates(&profile, &ui, locale.as_deref())
    }

    impl Win {
        fn new() -> Option<Self> {
            Self::new_with_candidates(current_language_candidates())
        }

        fn new_with_candidates(candidates: Vec<String>) -> Option<Self> {
            unsafe {
                let factory: ISpellCheckerFactory =
                    CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
                for tag in &candidates {
                    let name = HSTRING::from(tag.as_str());
                    if factory
                        .IsSupported(&name)
                        .map(|b| b.as_bool())
                        .unwrap_or(false)
                    {
                        if let Ok(checker) = factory.CreateSpellChecker(&name) {
                            return Some(Win {
                                checker,
                                lang: tag.clone(),
                                candidates,
                                utf16: Vec::with_capacity(64),
                            });
                        }
                    }
                }
                None
            }
        }

        fn fill_utf16(&mut self, word: &str) -> PCWSTR {
            self.utf16.clear();
            self.utf16.extend(word.encode_utf16());
            self.utf16.push(0);
            PCWSTR(self.utf16.as_ptr())
        }

        fn can_check(&self, word: &str) -> bool {
            !word.contains('\0') && super::can_judge(&self.lang, word)
        }

        fn check_chunk(&mut self, words: &[String]) -> windows::core::Result<Vec<bool>> {
            let mut batch = pack_word_batch(words, |word| self.can_check(word));
            let mut flags = vec![false; words.len()];
            if !batch.text.is_empty() {
                let ptr = self.fill_utf16(&batch.text);
                let errors = unsafe { self.checker.Check(ptr)? };
                loop {
                    let mut error = None;
                    let hr = unsafe { errors.Next(&mut error) };
                    hr.ok()?;
                    if hr == S_FALSE {
                        break;
                    }
                    let Some(error) = error else { break };
                    let start = unsafe { error.StartIndex()? } as usize;
                    if let Some(i) = find_span_at(&batch.spans, start) {
                        let idx = batch.spans[i].2;
                        // Windows can suggest deleting a repeated word across a newline.
                        // Only count it if the word is also wrong on its own.
                        if unsafe { error.CorrectiveAction()? } == CORRECTIVE_ACTION_DELETE {
                            batch.fallback.push(idx);
                        } else {
                            flags[idx] = true;
                        }
                    }
                }
            }
            for idx in batch.fallback {
                flags[idx] = self.check_word(&words[idx])?;
            }
            Ok(flags)
        }

        fn check_word(&mut self, word: &str) -> windows::core::Result<bool> {
            if word.is_empty() || !self.can_check(word) {
                return Ok(false);
            }
            let ptr = self.fill_utf16(word);
            let errors = unsafe { self.checker.Check(ptr)? };
            let mut error = None;
            let hr = unsafe { errors.Next(&mut error) };
            hr.ok()?;
            Ok(hr != S_FALSE && error.is_some())
        }

        fn suggest_word(&mut self, word: &str) -> windows::core::Result<Vec<String>> {
            let mut out = Vec::new();
            if word.is_empty() || word.contains('\0') {
                return Ok(out);
            }
            let ptr = self.fill_utf16(word);
            unsafe {
                let list = self.checker.Suggest(ptr)?;
                loop {
                    let mut item = [PWSTR::null()];
                    let mut fetched = 0u32;
                    let hr = list.Next(&mut item, Some(&mut fetched as *mut u32));
                    hr.ok()?;
                    if fetched == 0 {
                        break;
                    }
                    if let Ok(s) = item[0].to_string() {
                        out.push(s);
                    }
                    CoTaskMemFree(Some(item[0].0 as *const _));
                    if hr == S_FALSE {
                        break;
                    }
                }
            }
            Ok(out)
        }

        fn learn_word(&mut self, word: &str) -> windows::core::Result<()> {
            if word.is_empty() || word.contains('\0') {
                return Ok(());
            }
            let ptr = self.fill_utf16(word);
            unsafe { self.checker.Add(ptr) }
        }
    }

    #[test]
    fn batched_windows_spelling_matches_individual_checks() -> windows::core::Result<()> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        let _com = ComGuard(true);
        let factory: ISpellCheckerFactory =
            unsafe { CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)? };
        let mut candidates = current_language_candidates();
        candidates.insert(0, "en-US".to_owned());
        let mut supported = None;
        for tag in &candidates {
            if unsafe { factory.IsSupported(&HSTRING::from(tag.as_str()))? }.as_bool() {
                supported = Some(tag);
                break;
            }
        }
        let Some(tag) = supported else {
            eprintln!("Skipping Windows spelling parity: no dictionary for {candidates:?}");
            return Ok(());
        };
        let mut checker = Win::new_with_candidates(vec![tag.clone()])
            .expect("Windows advertised a dictionary but failed to create its spell checker");

        let mut compare = |words: &[String]| -> windows::core::Result<()> {
            let count = words.len();
            let start = Instant::now();
            let individual = words
                .iter()
                .map(|word| checker.check_word(word))
                .collect::<windows::core::Result<Vec<_>>>()?;
            let individual_time = start.elapsed();

            let start = Instant::now();
            let mut batched = Vec::with_capacity(count);
            for chunk in words.chunks(BATCH_WORDS) {
                batched.extend(checker.check_chunk(chunk)?);
            }
            let batch_time = start.elapsed();
            assert_eq!(batched.len(), count);
            for (i, word) in words.iter().enumerate() {
                assert_eq!(
                    batched[i], individual[i],
                    "batched vs individual for {tag} at {i}: {word:?}"
                );
            }
            println!(
                "Windows ISpellChecker {tag}: {count}/{count} match, \
                 individual {individual_time:?}, batched {batch_time:?}"
            );
            Ok(())
        };

        let mut cases: Vec<_> = "hello hello world mispellled mispellled world world \
            HELLO Hello TitleCase mixedCase MISPELLLED London london \
            word, (word) hello! don't it's well-known foo-baarrr \
            café naïve résumé 😀hello qzxvqq world😀 😀qzxvqq שלום مرحبا 中文 hello"
            .split_whitespace()
            .chain([
                "a\0b",
                "",
                "two words",
                "bad\tqzxvqq",
                "word word",
                "two\nlines",
                "qzxvqq",
            ])
            .map(str::to_owned)
            .collect();
        cases.resize_with(267, || "word".to_owned());
        for i in [126, 127, 128, 255, 256, 266] {
            cases[i] = "qzxvqq".to_owned();
        }
        compare(&cases)?;

        let passage = "The quick brown fox jumps over the lazy dog and finds a spelling errror in the document";
        for count in [256, 1000] {
            let words: Vec<_> = passage
                .split_whitespace()
                .cycle()
                .take(count)
                .map(str::to_owned)
                .collect();
            compare(&words)?;
        }
        Ok(())
    }
}

// ---- Linux: Hunspell dictionaries from the system (hunspell-en-us and the like).

#[cfg(target_os = "linux")]
async fn run<R: Runtime, T: Send + Default + 'static>(
    app: AppHandle<R>,
    f: impl FnOnce(&mut dyn Speller) -> T + Send + 'static,
) -> Result<T, String> {
    use tauri::Manager;
    let words = if linux::SPELLER.get().is_none() {
        app.path()
            .app_data_dir()
            .ok()
            .map(|d| d.join("spelling-words.txt"))
    } else {
        None
    };
    tauri::async_runtime::spawn_blocking(move || {
        let mutex =
            linux::SPELLER.get_or_init(|| std::sync::Mutex::new(linux::Hunspell::load(words)));
        let mut guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut *guard)
    })
    .await
    .map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
pub(crate) mod linux {
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock};

    pub static SPELLER: OnceLock<Mutex<Hunspell>> = OnceLock::new();

    pub struct Hunspell {
        dict: Option<spellbook::Dictionary>,
        /// The dictionary's language: `en_US`.
        lang: String,
        /// Where learned words are kept, one per line.
        words: Option<PathBuf>,
    }

    const DIRS: &[&str] = &[
        "/usr/share/hunspell",
        "/usr/share/myspell",
        "/usr/share/myspell/dicts",
        "/usr/local/share/hunspell",
        "/app/share/hunspell",
    ];

    /// The user's language, as Hunspell names dictionaries: `en_AU` from `en_AU.UTF-8`.
    pub fn language() -> Option<String> {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .find(|v| !v.is_empty() && v != "C" && v != "POSIX")
            .map(|v| v.split(['.', '@']).next().unwrap_or("").to_string())
    }

    /// The dictionary for the user's language, else another of the same language, else US English.
    pub fn find_dictionary(dirs: &[&Path], language: Option<&str>) -> Option<(PathBuf, PathBuf)> {
        let lang = language.unwrap_or("en_US");
        let base = lang.split('_').next().unwrap_or("en");
        let pair = |dir: &Path, name: &str| {
            let (aff, dic) = (
                dir.join(format!("{name}.aff")),
                dir.join(format!("{name}.dic")),
            );
            (aff.is_file() && dic.is_file()).then_some((aff, dic))
        };
        for name in [lang.to_string(), lang.replace('-', "_")] {
            if let Some(found) = dirs.iter().find_map(|d| pair(d, &name)) {
                return Some(found);
            }
        }
        let mut others: Vec<String> = dirs
            .iter()
            .filter_map(|d| std::fs::read_dir(d).ok())
            .flatten()
            .flatten()
            .filter_map(|e| {
                e.file_name()
                    .to_str()?
                    .strip_suffix(".dic")
                    .map(str::to_string)
            })
            .filter(|n| n == base || n.starts_with(&format!("{base}_")))
            .collect();
        others.sort();
        others.push("en_US".to_string());
        others
            .iter()
            .find_map(|n| dirs.iter().find_map(|d| pair(d, n)))
    }

    impl Hunspell {
        pub fn load(words: Option<PathBuf>) -> Self {
            let dirs: Vec<&Path> = DIRS.iter().map(Path::new).collect();
            let found = find_dictionary(&dirs, language().as_deref());
            let lang = found
                .as_ref()
                .and_then(|(aff, _)| aff.file_stem())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let dict = found.and_then(|(aff, dic)| {
                let aff = std::fs::read_to_string(aff).ok()?;
                let dic = std::fs::read_to_string(dic).ok()?;
                spellbook::Dictionary::new(&aff, &dic).ok()
            });
            let mut s = Hunspell { dict, lang, words };
            if let (Some(dict), Some(path)) = (&mut s.dict, &s.words) {
                for w in std::fs::read_to_string(path)
                    .unwrap_or_default()
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                {
                    let _ = dict.add(w.trim());
                }
            }
            s
        }

        #[cfg(test)]
        pub fn from_files(aff: &str, dic: &str) -> Self {
            Hunspell {
                dict: spellbook::Dictionary::new(aff, dic).ok(),
                lang: "en_US".into(),
                words: None,
            }
        }
    }

    impl super::Speller for Hunspell {
        fn misspelled(&mut self, words: &[String]) -> Vec<String> {
            let Some(dict) = &self.dict else {
                return Vec::new();
            };
            words
                .iter()
                .filter(|w| super::can_judge(&self.lang, w) && !dict.check(w))
                .cloned()
                .collect()
        }

        fn suggest(&mut self, word: &str) -> Vec<String> {
            let mut out = Vec::new();
            if let Some(dict) = &self.dict {
                dict.suggest(word, &mut out);
            }
            out
        }

        fn learn(&mut self, word: &str) {
            if let Some(dict) = &mut self.dict {
                let _ = dict.add(word);
            }
            if let Some(path) = &self.words {
                use std::io::Write;
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                {
                    let _ = writeln!(f, "{word}");
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::super::Speller;
        use super::*;

        #[test]
        fn words_in_another_alphabet_are_left_to_their_own_checker() {
            use super::super::can_judge;
            assert!(can_judge("en_US", "hello") && can_judge("he_IL", "hello"));
            assert!(!can_judge("en_US", "שלום") && !can_judge("en-US", "مرحبا"));
            assert!(
                can_judge("he_IL", "שלום")
                    && can_judge("he-IL", "שלום")
                    && can_judge("ar", "مرحبا")
            );
            assert!(!can_judge("ar_EG", "שלום"));
        }

        #[test]
        fn finds_the_users_language_or_falls_back() {
            let dir = tempfile::tempdir().unwrap();
            for n in ["en_US", "en_GB", "de_DE"] {
                std::fs::write(dir.path().join(format!("{n}.aff")), "").unwrap();
                std::fs::write(dir.path().join(format!("{n}.dic")), "0\n").unwrap();
            }
            let dirs = [dir.path()];
            let name = |l: Option<&str>| {
                find_dictionary(&dirs, l)
                    .map(|(a, _)| a.file_stem().unwrap().to_string_lossy().into_owned())
            };
            assert_eq!(name(Some("de_DE")).as_deref(), Some("de_DE"));
            // No Australian dictionary: another English one.
            assert_eq!(name(Some("en_AU")).as_deref(), Some("en_GB"));
            assert_eq!(name(Some("fr_FR")).as_deref(), Some("en_US"));
            assert_eq!(name(None).as_deref(), Some("en_US"));
        }

        #[test]
        fn checks_suggests_and_learns_with_the_system_dictionary() {
            let dirs: Vec<&Path> = DIRS.iter().map(Path::new).collect();
            let Some((aff, dic)) = find_dictionary(&dirs, Some("en_US")) else {
                eprintln!("no Hunspell dictionary installed; skipped");
                return;
            };
            let mut s = Hunspell::from_files(
                &std::fs::read_to_string(aff).unwrap(),
                &std::fs::read_to_string(dic).unwrap(),
            );
            let words: Vec<String> = ["The", "quick", "brwon", "fox", "doesn't", "jumpped"]
                .iter()
                .map(|w| w.to_string())
                .collect();
            assert_eq!(s.misspelled(&words), ["brwon", "jumpped"]);
            assert!(s.suggest("brwon").iter().any(|w| w == "brown"));
            s.learn("Writan");
            assert!(s.misspelled(&["Writan".to_string()]).is_empty());
        }
    }
}

// ---- Elsewhere: no checker.

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
async fn run<R: Runtime, T: Send + Default + 'static>(
    _app: AppHandle<R>,
    _f: impl FnOnce(&mut dyn Speller) -> T + Send + 'static,
) -> Result<T, String> {
    Ok(T::default())
}

#[cfg(test)]
mod batch_tests {
    use super::{find_span_at, pack_word_batch, BATCH_WORDS};

    #[test]
    fn excluded_words_do_not_shift_indices_or_enter_the_fallback() {
        let words = ["a\0b", "hello", "x\0 y", "two words", "world"].map(str::to_owned);
        let batch = pack_word_batch(&words, |word| !word.contains('\0'));
        assert_eq!(batch.text, "hello\nworld");
        assert_eq!(batch.spans, [(0, 5, 1), (6, 11, 4)]);
        assert_eq!(batch.fallback, [3]);
    }

    #[test]
    fn packs_ascii_unicode_and_surrogate_pair_utf16_spans() {
        let words: Vec<String> = ["hello", "café", "a😀b", "don't", "two words", ""]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let batch = pack_word_batch(&words, |_| true);
        assert_eq!(batch.text, "hello\ncafé\na😀b\ndon't");
        // "hello" = 5, \n = 1 -> "café" at 6..10, \n = 1 -> "a😀b" (1+2+1=4 UTF-16 units) at 11..15, \n = 1 -> "don't" at 16..21
        assert_eq!(
            batch.spans,
            vec![(0, 5, 0), (6, 10, 1), (11, 15, 2), (16, 21, 3)]
        );
        assert_eq!(batch.total_utf16, 21);
        assert_eq!(batch.fallback, vec![4]);
        const { assert!(BATCH_WORDS >= 64) };

        // Exact boundaries and interior offsets map back to the right word; newlines map to None.
        assert_eq!(find_span_at(&batch.spans, 0), Some(0));
        assert_eq!(find_span_at(&batch.spans, 4), Some(0));
        assert_eq!(find_span_at(&batch.spans, 5), None); // '\n'
        assert_eq!(find_span_at(&batch.spans, 6), Some(1));
        assert_eq!(find_span_at(&batch.spans, 12), Some(2)); // inside emoji surrogate pair
        assert_eq!(find_span_at(&batch.spans, 15), None); // '\n'
        assert_eq!(find_span_at(&batch.spans, 20), Some(3));
        assert_eq!(find_span_at(&batch.spans, 21), None);
    }
}

#[cfg(test)]
mod windows_language_tests {
    use super::windows_language_candidates;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|t| (*t).to_string()).collect()
    }

    #[test]
    fn australian_profile_prefers_en_au_then_en_gb_before_en_us() {
        assert_eq!(
            windows_language_candidates(&s(&["en-AU", "en-US"]), &s(&["en-US"]), Some("en-US")),
            s(&["en-AU", "en-GB", "en-US"])
        );
    }

    #[test]
    fn australian_regional_format_overrides_default_us_profile() {
        assert_eq!(
            windows_language_candidates(&s(&["en-US"]), &s(&["en-US"]), Some("en-AU")),
            s(&["en-AU", "en-GB", "en-US"])
        );
    }

    #[test]
    fn english_variants_fall_back_to_english_before_other_languages() {
        assert_eq!(
            windows_language_candidates(&s(&["en-AU", "fr-FR"]), &s(&["en-AU"]), Some("en-AU")),
            s(&["en-AU", "en-GB", "en-US", "fr-FR"])
        );
    }

    #[test]
    fn us_english_stays_en_us_only() {
        assert_eq!(
            windows_language_candidates(&s(&["en-US"]), &s(&["en-US"]), Some("en-US")),
            s(&["en-US"])
        );
    }

    #[test]
    fn non_english_falls_back_to_en_us_without_injecting_en_gb() {
        assert_eq!(
            windows_language_candidates(&s(&["de-DE"]), &s(&["de-DE"]), Some("de-DE")),
            s(&["de-DE", "en-US"])
        );
    }

    #[test]
    fn empty_inputs_fall_back_to_en_us() {
        assert_eq!(windows_language_candidates(&[], &[], None), s(&["en-US"]));
    }
}
