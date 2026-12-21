use jade_docx_reader::word_platform::{set_word_layout_platform, WordLayoutPlatform};
use jade_docx_reader::{RunProperties, StylesPart};

/// Word for Mac switches the toggles of every style in a chain. Windows Word
/// takes a chain's nearest value, and a level switches the text only where it
/// differs from the document default.
fn toggled(
    platform: WordLayoutPlatform,
    default: bool,
    base: bool,
    child: bool,
    character: bool,
) -> bool {
    match platform {
        WordLayoutPlatform::Mac => default ^ base ^ child ^ character,
        WordLayoutPlatform::Windows => default ^ (child ^ default) ^ (character ^ default),
    }
}

macro_rules! check_toggle {
    ($name:ident, $tag:literal, $field:ident) => {
#[test]
fn $name() {
    for platform in [WordLayoutPlatform::Mac, WordLayoutPlatform::Windows] {
    set_word_layout_platform(platform);
    for default in [false, true] {
        for base in [false, true] {
            for child in [false, true] {
                for character in [false, true] {
                    let tag = $tag;
                    let xml = format!(r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:{tag} w:val="{default}"/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:styleId="Base"><w:rPr><w:{tag} w:val="{base}"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Child"><w:basedOn w:val="Base"/><w:rPr><w:{tag} w:val="{child}"/></w:rPr></w:style>
<w:style w:type="character" w:styleId="Character"><w:rPr><w:{tag} w:val="{character}"/></w:rPr></w:style>
</w:styles>"#);
                    let styles = StylesPart::from_xml(&xml).unwrap();
                    for direct in [None, Some(false), Some(true)] {
                        let properties = RunProperties {
                            style: Some("Character".into()),
                            $field: direct,
                            ..Default::default()
                        };
                        let resolved = styles.resolve_effective_run_properties(Some("Child"), Some(&properties)).unwrap();
                        assert_eq!(resolved.$field, Some(direct.unwrap_or(toggled(platform, default, base, child, character))),
                            "{platform:?}: defaults={default}, base={base}, child={child}, character={character}, direct={direct:?}");
                    }
                }
            }
        }
    }
    }
}
    };
}

check_toggle!(
    bold_styles_toggle_and_direct_formatting_overrides,
    "b",
    bold
);
check_toggle!(
    bold_complex_styles_toggle_and_direct_formatting_overrides,
    "bCs",
    bold_complex
);
check_toggle!(
    italic_styles_toggle_and_direct_formatting_overrides,
    "i",
    italic
);
check_toggle!(
    italic_complex_styles_toggle_and_direct_formatting_overrides,
    "iCs",
    italic_complex
);
check_toggle!(
    caps_styles_toggle_and_direct_formatting_overrides,
    "caps",
    caps
);
check_toggle!(
    small_caps_styles_toggle_and_direct_formatting_overrides,
    "smallCaps",
    small_caps
);
check_toggle!(
    strike_styles_toggle_and_direct_formatting_overrides,
    "strike",
    strike
);
check_toggle!(
    outline_styles_toggle_and_direct_formatting_overrides,
    "outline",
    outline
);
check_toggle!(
    shadow_styles_toggle_and_direct_formatting_overrides,
    "shadow",
    shadow
);
check_toggle!(
    emboss_styles_toggle_and_direct_formatting_overrides,
    "emboss",
    emboss
);
check_toggle!(
    imprint_styles_toggle_and_direct_formatting_overrides,
    "imprint",
    imprint
);
check_toggle!(
    vanish_styles_toggle_and_direct_formatting_overrides,
    "vanish",
    vanish
);

#[test]
fn a_first_line_and_a_hanging_indent_replace_each_other() {
    let styles = StylesPart::from_xml(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:style w:type="paragraph" w:styleId="Hanging"><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="First"><w:basedOn w:val="Hanging"/><w:pPr><w:ind w:firstLine="200"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Zero"><w:basedOn w:val="Hanging"/><w:pPr><w:ind w:firstLine="0"/></w:pPr></w:style>
<w:style w:type="paragraph" w:styleId="Back"><w:basedOn w:val="First"/><w:pPr><w:ind w:hanging="100"/></w:pPr></w:style>
</w:styles>"#,
    )
    .unwrap();
    for (style, first_line, hanging) in [
        ("First", Some(10.0), None),
        ("Zero", Some(0.0), None),
        ("Back", None, Some(5.0)),
    ] {
        let indent = styles
            .resolve_paragraph_properties(style)
            .and_then(|properties| properties.indent)
            .unwrap();
        assert_eq!(indent.left, Some(36.0), "{style}");
        assert_eq!(
            (indent.first_line, indent.hanging),
            (first_line, hanging),
            "{style}"
        );
    }
}
