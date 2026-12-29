"""Generate picture-tab fixtures with trailing blanks in separate runs."""

import argparse
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED

from generate_windows_bordered_proportional_picture_cases import FIXTURES, picture_position_tab_ending_variants


def run_boundary_cases(kind, mode):
    for case, _, _, _, suffix, tail in picture_position_tab_ending_variants(kind):
        name = case[0]
        if len(suffix) != 2 or tail is not None:
            raise ValueError(f'{kind} must end in two blanks')
        yield name.replace(kind, f'{kind}-{mode}'), name, suffix


def tracked_move(content, side):
    range_id, revision_id = (541, 542) if side == 'From' else (543, 544)
    author = 'w:author="Word Oracle" w:date="2026-01-01T00:00:00Z"'
    return (
        f'<w:move{side}RangeStart w:id="{range_id}" w:name="PictureTabMove" {author}/>'
        f'<w:move{side} w:id="{revision_id}" {author}>{content}</w:move{side}>'
        f'<w:move{side}RangeEnd w:id="{range_id}"/>'
    )


def generate(output, kind, mode):
    revision_mode = {'view-del': 'orig-del-break', 'view-move': 'move-to-break', 'link-ins': 'ins-break', 'sdt-del': 'orig-del-break', 'rev-old': 'orig-del-break', 'rev-new': 'ins-break'}.get(mode, mode)
    visible = '<w:r><w:t xml:space="preserve"> Closing'
    blank = '<w:r><w:t xml:space="preserve">'
    end = '</w:t></w:r>'
    before_break = kind.startswith('kept-tab-after-')
    delimiter = '<w:br' if before_break else '</w:r>'
    wraps_break = revision_mode in ('link-break', 'sdt-break', 'link-sdt', 'sdt-link', 'ins-break', 'orig-del-break', 'move-from-break', 'move-to-break')
    if wraps_break and not before_break:
        raise ValueError(f'{kind} does not have an explicit break')
    properties = {
        'styled': '<w:rPr><w:color w:val="146B8C"/></w:rPr>',
        'small': '<w:rPr><w:sz w:val="16"/></w:rPr>',
        'large': '<w:rPr><w:sz w:val="36"/></w:rPr>',
    }
    text_tag = "w:delText" if revision_mode in ("del-space", "orig-del-break") else "w:t"
    second = f'<w:r>{properties.get(revision_mode, "")}<{text_tag} xml:space="preserve">'
    link = '<w:hyperlink w:anchor="PictureTabTail" w:history="1">'
    target = ('<w:bookmarkStart w:id="419" w:name="PictureTabTail"/>'
              '<w:bookmarkEnd w:id="419"/>')
    control = '<w:sdt><w:sdtPr><w:id w:val="419"/>'
    rich = control + '</w:sdtPr><w:sdtContent>'
    plain = control + '<w:text/></w:sdtPr><w:sdtContent>'
    end_control = '</w:sdtContent></w:sdt>'
    end_link = '</w:hyperlink>'
    wrappers = {
        'bookmark': ('<w:bookmarkStart w:id="412" w:name="TabSuffix"/>', '<w:bookmarkEnd w:id="412"/>'),
        'hyperlink': (link, end_link + target),
        'link-break': (link, end_link + target),
        'content-control': (plain, end_control),
        'sdt-break': (rich, end_control),
        'link-sdt': (link + rich, end_control + end_link + target),
        'sdt-link': (rich + link, end_link + end_control + target),
        'ins-break': ('<w:ins w:id="531" w:author="Word Oracle" w:date="2026-01-01T00:00:00Z">', '</w:ins>'),
        'orig-ins-space': ('<w:ins w:id="533" w:author="Word Oracle" w:date="2026-01-01T00:00:00Z">', '</w:ins>'),
        'orig-del-break': ('<w:del w:id="534" w:author="Word Oracle" w:date="2026-01-01T00:00:00Z">', '</w:del>'),
        'del-space': ('<w:del w:id="532" w:author="Word Oracle" w:date="2026-01-01T00:00:00Z">', '</w:del>'),
    }
    opening, closing = wrappers.get(revision_mode, ('', ''))
    output.mkdir(parents=True, exist_ok=True)
    for name, original, suffix in run_boundary_cases(kind, mode):
        with (
            ZipFile(FIXTURES / f'{original}.docx') as seed,
            ZipFile(output / f'{name}.docx', 'w', ZIP_DEFLATED) as document,
        ):
            for part in seed.infolist():
                data = seed.read(part)
                if part.filename == 'word/document.xml':
                    xml = data.decode()
                    before = visible + suffix + '</w:t>' + delimiter
                    if xml.count(before) != 1:
                        raise ValueError(f'{original} does not have the expected Closing run')
                    left = visible + end + blank + suffix[0] + end
                    tail = second + suffix[1] + f'</{text_tag}></w:r>'
                    leading, _, remaining = xml.partition(before)
                    if wraps_break:
                        break_content, run_end, remaining = remaining.partition('</w:r>')
                        if not run_end or '<w:p' in break_content:
                            raise ValueError(f'{original} does not have a break run')
                        tail += '<w:r>' + delimiter + break_content + run_end
                    if revision_mode == 'orig-del-break':
                        tail = tail.replace('<w:t>', '<w:delText>').replace('</w:t>', '</w:delText>')
                    after = left + opening + tail + closing
                    if mode == 'link-ins':
                        after = left + link + opening + tail + closing + end_link + target
                    elif mode == 'sdt-del':
                        after = left + rich + opening + tail + closing + end_control
                    elif mode == 'rev-old':
                        inserted = ('<w:ins w:id="535" w:author="Word Oracle" w:date="2026-01-01T00:00:00Z">'
                                    '<w:r><w:t xml:space="preserve"> Replacement</w:t></w:r></w:ins>')
                        after = left + rich + opening + tail + closing + inserted + end_control
                    elif mode == 'rev-new':
                        deleted = ('<w:del w:id="536" w:author="Word Oracle" w:date="2026-01-01T00:00:00Z">'
                                   '<w:r><w:delText xml:space="preserve"> Replaced</w:delText></w:r></w:del>')
                        after = left + rich + deleted + opening + tail + closing + end_control
                    if revision_mode in ('move-from-break', 'move-to-break'):
                        earlier, later = ('To', 'From') if revision_mode == 'move-from-break' else ('From', 'To')
                        after = tracked_move(tail, earlier) + left + tracked_move(tail, later)
                    if before_break and not wraps_break:
                        after += '<w:r>' + delimiter
                    data = (leading + after + remaining).encode()
                elif part.filename == 'word/settings.xml' and mode in ('view-del', 'view-move'):
                    anchor = b'<w:defaultTabStop '
                    if data.count(anchor) != 1 or b'<w:revisionView' in data:
                        raise ValueError(f'{original} does not have the expected revision settings')
                    setting = b'<w:revisionView w:markup="true" w:insDel="false"/>'
                    data = data.replace(anchor, setting + anchor)
                document.writestr(part, data)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('kind')
    parser.add_argument('mode', choices=('split', 'styled', 'bookmark', 'small', 'large', 'hyperlink', 'content-control', 'link-break', 'sdt-break', 'link-sdt', 'sdt-link', 'ins-break', 'del-space', 'orig-ins-space', 'orig-del-break', 'move-from-break', 'move-to-break', 'view-del', 'view-move', 'link-ins', 'sdt-del', 'rev-old', 'rev-new'))
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    generate(args.output, args.kind, args.mode)
