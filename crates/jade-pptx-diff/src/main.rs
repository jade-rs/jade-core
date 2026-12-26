//! 確認用の CLI。
//!
//! ```bash
//! pptx-diff old.pptx new.pptx   # 差分 JSON を標準出力へ (差分があれば終了コード 1)
//! pptx-diff --ir deck.pptx      # 描画用の中間表現を標準出力へ
//! ```

use std::path::PathBuf;

use pptx_diff::{diff_files, diff_files_with_ruri, load_presentation_file, DiffOptions, Limits};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();

    if let ["--ir", path] = args.as_slice() {
        let deck = load_presentation_file(&PathBuf::from(path), &Limits::default())?;
        println!("{}", serde_json::to_string_pretty(&deck)?);
        return Ok(());
    }

    let (old, new, ruri) = match args.as_slice() {
        ["--ruri-30m", old, new] | [old, new, "--ruri-30m"] => (old, new, true),
        [old, new] => (old, new, false),
        _ => {
            eprintln!("usage: pptx-diff [--ruri-30m] <old.pptx> <new.pptx>");
            eprintln!("       pptx-diff --ir <file.pptx>");
            std::process::exit(2);
        }
    };
    let compare = if ruri {
        diff_files_with_ruri
    } else {
        diff_files
    };
    let diff = compare(
        &PathBuf::from(old),
        &PathBuf::from(new),
        &Limits::default(),
        &DiffOptions::default(),
    )?;
    println!("{}", serde_json::to_string_pretty(&diff)?);
    if diff.has_changes() {
        std::process::exit(1);
    }
    Ok(())
}
