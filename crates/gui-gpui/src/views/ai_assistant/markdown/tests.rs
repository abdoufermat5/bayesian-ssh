use super::parser::{MdBlock, parse_inline_markdown, parse_markdown_blocks};

#[test]
fn parses_headings_lists_code_and_tables() {
    let md = "### Résumé\n\nTout **fonctionne** avec `nginx -t`.\n\n- Étape **une**\n1. Lancer\n\n```bash\nsudo systemctl reload nginx\n```\n\n| Col A | Col B |\n|---|---|\n| 1 | `ok` |\n";
    let blocks = parse_markdown_blocks(md);
    assert!(matches!(&blocks[0], MdBlock::Heading { level: 3, text } if text == "Résumé"));
    assert!(matches!(&blocks[1], MdBlock::Paragraph(_)));
    assert!(matches!(&blocks[2], MdBlock::BulletItem { depth: 0, .. }));
    assert!(matches!(&blocks[3], MdBlock::NumberedItem { marker, .. } if marker == "1."));
    assert!(matches!(
        &blocks[4],
        MdBlock::CodeBlock { lang, unclosed: false, .. } if lang == "bash"
    ));
    assert!(matches!(
        &blocks[5],
        MdBlock::Table { headers, rows } if headers.len() == 2 && rows.len() == 1
    ));
}

#[test]
fn handles_unclosed_code_fence_while_streaming() {
    let md = "Analyse :\n```sh\ndf -h";
    let blocks = parse_markdown_blocks(md);
    assert_eq!(blocks.len(), 2);
    assert!(matches!(
        &blocks[1],
        MdBlock::CodeBlock { lang, code, unclosed: true }
            if lang == "sh" && code == "df -h"
    ));
}

#[test]
fn inline_spans_are_sorted_non_overlapping_and_utf8_safe() {
    let input = "Vérifie **état** de `nginx.service`, *rapidement* ~~ancien~~ [docs](https://example.com) — fin.";
    let (plain, spans) = parse_inline_markdown(input);
    assert_eq!(
        plain,
        "Vérifie état de nginx.service, rapidement ancien docs — fin."
    );
    let mut prev_end = 0;
    for span in &spans {
        assert!(span.range.start >= prev_end);
        assert!(span.range.start < span.range.end);
        assert!(plain.is_char_boundary(span.range.start));
        assert!(plain.is_char_boundary(span.range.end));
        prev_end = span.range.end;
    }
    assert_eq!(spans.len(), 5);
}
