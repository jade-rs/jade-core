//! Reproduce the Mac release gate's one-character edit across every DOCX fixture.
//!
//! Run from the repository root with an output directory outside the fixture tree:
//! `cargo run -p jade-docx-editor --example mac_release_roundtrip -- /tmp/jade-release-roundtrip`

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use jade_docx_editor::commands::insert_text::InsertTextCommand;
use jade_docx_editor::commands::{CommandContext, CommandExecutor};
use jade_docx_editor::word_document::WordDocument;
use jade_docx_layout::selection::{SelectionRange, TextPosition};
use jade_docx_reader::field_runs;

/// Large DOCX load/edit/export futures need more than a thread gets by default.
const STACK_SIZE: usize = 16 * 1024 * 1024;

fn main() -> Result<(), Box<dyn Error>> {
    let output = PathBuf::from(std::env::args().nth(1).ok_or("output directory required")?);
    fs::create_dir_all(&output)?;
    let fixture_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../public/fixtures");
    let mut fixtures = fs::read_dir(fixture_dir)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    fixtures.retain(|fixture| {
        fixture.extension().and_then(|extension| extension.to_str()) == Some("docx")
    });
    fixtures.sort();

    // Documents differ a lot in size, so each thread takes the next one left.
    let next = AtomicUsize::new(0);
    let edited = AtomicUsize::new(0);
    let work = || -> Result<(), String> {
        while let Some(fixture) = fixtures.get(next.fetch_add(1, Ordering::Relaxed)) {
            if round_trip(fixture, &output)
                .map_err(|error| format!("{}: {error}", fixture.display()))?
            {
                edited.fetch_add(1, Ordering::Relaxed);
            }
        }
        Ok(())
    };
    let threads = std::thread::available_parallelism().map_or(1, |threads| threads.get());
    std::thread::scope(|scope| -> Result<(), Box<dyn Error>> {
        let workers = (0..threads)
            .map(|index| {
                std::thread::Builder::new()
                    .name(format!("mac-release-roundtrip-{index}"))
                    .stack_size(STACK_SIZE)
                    .spawn_scoped(scope, work)
            })
            .collect::<Result<Vec<_>, _>>()?;
        for worker in workers {
            worker
                .join()
                .map_err(|_| "roundtrip audit worker panicked")??;
        }
        Ok(())
    })?;
    println!(
        "exported and reopened {} fixtures; edited {}",
        fixtures.len(),
        edited.into_inner()
    );
    Ok(())
}

/// Types a character into the document, saves it and opens it again. Answers
/// whether it had a paragraph to type in.
fn round_trip(fixture: &Path, output: &Path) -> Result<bool, Box<dyn Error>> {
    let bytes = fs::read(fixture)?;
    let mut document =
        futures::executor::block_on(WordDocument::load(&bytes, &Default::default()))?;
    let output_file = output.join(fixture.file_name().ok_or("fixture has no name")?);
    if let Some((_, xml)) = document
        .source_xml_parts()
        .find(|(name, _)| *name == "word/document.xml")
    {
        if let std::borrow::Cow::Owned(normalized) = field_runs::normalize(xml)? {
            fs::write(output_file.with_extension("runs.xml"), normalized)?;
        }
    }
    let edits = document.paragraph_count() > 0;
    if edits {
        let range = SelectionRange::collapsed(TextPosition::new(0, 0));
        let mut selection = Some(range);
        CommandExecutor::new().execute(
            Box::new(InsertTextCommand::new(range, "Z".into(), None)),
            &mut CommandContext::new(&mut document, &mut selection),
        )?;
    }
    let exported = document.export_docx()?;
    futures::executor::block_on(WordDocument::load(&exported, &Default::default()))?;
    fs::write(output_file, exported)?;
    Ok(edits)
}
