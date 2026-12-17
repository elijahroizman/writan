//! Times the system checker against a cache of its answers, for the Word
//! editor's live spelling. Usage: check_bench PARAGRAPHS.txt [RUNS]
//! Each line of the file is one paragraph. Prints JSON with milliseconds.
use std::collections::{HashMap, HashSet};
use std::time::Instant;

fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for w in text.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’')) {
        let w = w.trim_matches(['\'', '’']);
        if w.chars().count() < 2
            || w.chars().any(char::is_numeric)
            || (w.to_uppercase() == w && w.to_lowercase() != w)
        {
            continue;
        }
        out.push(w.to_owned());
    }
    out
}

fn unique(paras: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    paras
        .iter()
        .flat_map(|p| words(p))
        .filter(|w| seen.insert(w.clone()))
        .collect()
}

#[cfg(target_os = "linux")]
fn checker() -> impl FnMut(&[String]) -> Vec<String> {
    use writan_spelling::Speller;
    let mut s = writan_spelling::linux::Hunspell::load(None);
    move |words| s.misspelled(words)
}

#[cfg(windows)]
fn checker() -> impl FnMut(&[String]) -> Vec<String> {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark()
        }
    }
    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        let mut f = std::pin::pin!(f);
        let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
        let mut cx = Context::from_waker(&waker);
        loop {
            if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
                return v;
            }
            std::thread::park()
        }
    }
    // The app sends each check to the checker's COM thread, as here.
    |words: &[String]| {
        let words = words.to_vec();
        block_on(writan_spelling::win::dispatch(move |s| {
            s.misspelled(&words)
        }))
        .unwrap()
    }
}

#[cfg(target_os = "macos")]
fn checker() -> impl FnMut(&[String]) -> Vec<String> {
    |words: &[String]| {
        words
            .chunks(writan_spelling::MAC_BATCH_WORDS)
            .flat_map(writan_spelling::mac::check_chunk)
            .collect()
    }
}

fn stats(mut v: Vec<f64>) -> String {
    v.sort_by(f64::total_cmp);
    format!(
        "{{\"median\":{:.3},\"min\":{:.3},\"max\":{:.3}}}",
        v[v.len() / 2],
        v[0],
        v[v.len() - 1]
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let text = std::fs::read_to_string(&args[1]).expect("paragraph file");
    let runs: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(7);
    let paras: Vec<String> = text.lines().map(str::to_owned).collect();
    let all = unique(&paras);
    // An edit checks the paragraph it changed, here the longest one.
    let longest = paras
        .iter()
        .max_by_key(|p| p.len())
        .cloned()
        .unwrap_or_default();
    let one = unique(&[longest]);
    let mut check = checker();
    let wrong = check(&all);
    let known: HashMap<String, bool> = all
        .iter()
        .map(|w| (w.clone(), !wrong.contains(w)))
        .collect();
    let time = |f: &mut dyn FnMut()| {
        (0..runs)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1000.
            })
            .collect::<Vec<_>>()
    };
    let lookup = |list: &[String]| {
        let ask: Vec<&String> = list.iter().filter(|w| !known.contains_key(*w)).collect();
        assert!(ask.is_empty());
        list.iter()
            .filter(|w| known.get(*w) == Some(&false))
            .count()
    };
    let full_checker = time(&mut || drop(check(&all)));
    let full_cache = time(&mut || {
        std::hint::black_box(lookup(&all));
    });
    let edit_checker = time(&mut || drop(check(&one)));
    let edit_cache = time(&mut || {
        std::hint::black_box(lookup(&one));
    });
    println!(
        "{{\"file\":{:?},\"paragraphs\":{},\"uniqueWords\":{},\"editWords\":{},\"misspelled\":{},\"fullChecker\":{},\"fullCache\":{},\"editChecker\":{},\"editCache\":{}}}",
        args[1],
        paras.len(),
        all.len(),
        one.len(),
        wrong.len(),
        stats(full_checker),
        stats(full_cache),
        stats(edit_checker),
        stats(edit_cache)
    );
}
