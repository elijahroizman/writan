//! Converts files from the command line, as the app does:
//!
//! `cargo run --release -p office-import-wasm --example convert -- <out folder> <files…>`
//!
//! Prints a line for each: `ok` or `error`, milliseconds, the file, and the message.

use std::path::Path;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("a folder for the converted files");
    for file in args {
        let path = Path::new(&file);
        let format = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let bytes = std::fs::read(path).expect("a file to read");
        let start = Instant::now();
        let done = std::panic::catch_unwind(|| match format.as_str() {
            "ppt" => office_ppt_wasm::convert_ppt_bytes(bytes),
            _ => office_import_wasm::convert_bytes(bytes, &format),
        })
        .unwrap_or_else(|_| Err("PANIC".into()));
        let took = start.elapsed().as_millis();
        match done {
            Ok(bytes) => {
                let to = match format.as_str() {
                    "doc" | "rtf" | "odt" => "docx",
                    "ppt" | "odp" => "pptx",
                    _ => "xlsx",
                };
                let name = format!("{}.{to}", path.file_name().unwrap_or_default().to_string_lossy());
                std::fs::write(Path::new(&out).join(name), bytes).expect("a folder to write in");
                println!("ok\t{took}\t{file}\t");
            }
            Err(e) => println!("error\t{took}\t{file}\t{e}"),
        }
    }
}
