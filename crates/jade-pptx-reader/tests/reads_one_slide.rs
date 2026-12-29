//! Reading one slide's XML alone gives what the whole package holds.

use jade_opc::OpcPackage;
use jade_pptx_reader::{read_presentation, read_slide_xml};

#[test]
fn one_slide_reads_as_it_does_from_the_whole_package() {
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/../../public/fixtures");
    let mut slides = 0;
    for entry in std::fs::read_dir(fixtures).expect("fixtures") {
        let path = entry.expect("entry").path();
        if path.extension().is_none_or(|extension| extension != "pptx") {
            continue;
        }
        let bytes = std::fs::read(&path).expect("read");
        let package = OpcPackage::open(&bytes).expect("package");
        let presentation = read_presentation(&package).expect("presentation");
        for (index, slide) in presentation.slides.iter().enumerate() {
            assert_eq!(
                read_slide_xml(&bytes, index).expect("slide"),
                package.part_str(&slide.part_name).expect("part"),
                "{} slide {index}",
                path.display()
            );
            slides += 1;
        }
        assert_eq!(
            read_slide_xml(&bytes, presentation.slides.len()).expect("no slide"),
            None
        );
    }
    assert!(slides > 0);
}
