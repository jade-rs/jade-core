#!/usr/bin/env python3
"""Measure paragraph and row pairing on generated Office files with known edits."""
import argparse
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from docx import Document
from openpyxl import Workbook
from pptx import Presentation
from pptx.util import Inches


# Old text, intended revision, competing insertion. None means the old text
# was deleted and both new lines are insertions. The examples are synthetic.
CALIBRATION = [
    ("毎月末に利用状況を担当部署へ提出する。", "各月の最終日に使用実績を所管部門へ送る。", "利用の申請は管理画面から行ってください。"),
    ("避難経路を塞ぐ荷物はすぐに移動してください。", "非常口への通路に置いた物は速やかに片付けること。", "避難訓練の実施日を掲示板に掲載する。"),
    ("返品を希望する場合は到着から二週間以内に手続きしてください。", "商品を返送したい方は、受け取り後十四日以内にお申し込みください。", "返品手数料は返金額から差し引きます。"),
    ("作業が終わったら共有端末からログアウトしてください。", "業務終了時は共用のコンピューターからサインアウトすること。", "端末の設定変更は管理者に申請する。"),
    ("許可を受けた職員だけが倉庫に入ることができます。", "物品保管庫への立ち入りは、承認済みのスタッフに限ります。", "倉庫内の備品は毎週金曜日に点検する。"),
    ("出張の申請は旅程が確定した時点で提出してください。", "移動の日程が決まったら、すぐに出張届を出すこと。", "出張先で発生した交通費には上限があります。"),
    ("担当者が不在のときは代理の職員が依頼を承る。", "窓口の責任者が席を外している場合、代行者が要望を受け付けます。", "担当者の連絡先は庁内の名簿で確認できます。"),
    ("購買の前に複数の業者から見積書を入手してください。", "発注する前に、二社以上の取引先から価格の提示を受けること。", "業者への発注は専用フォームから行います。"),
    ("提出した報告書は五年間保存する。", "提出済みの報告書は保存期限を七年とする。", "報告書の様式は指定のサイトから取得できます。"),
    ("受付開始予定日は三月十日とする。", "受付開始予定日は三月十七日とする。", "受け付けはオンラインで行います。"),
    ("参加費は一人につき五千円を徴収します。", "参加費は一人につき六千円を徴収します。", "参加登録は開催日の前日まで受け付けます。"),
    ("通知を受けた職員は添付ファイルを保存してください。", "通知を受けた職員は添付ファイルを削除してください。", "ファイル名は日付の後に部署名を入れます。"),
    ("予約を変更するには窓口に電話してください。", None, "予約に必要な書類は窓口で受け取れます。"),
    ("設備点検の結果は担当課長に報告する。", None, "設備の定期点検は施設管理課が実施します。"),
    ("雇用契約の変更には人事部の事前承認が必要です。", None, "雇用契約書のひな形は人事部から取得してください。"),
    ("決算資料は会計担当に電子メールで送付する。", None, "次回の決算説明会に会計担当も出席します。"),
    ("受講者には修了証を郵便で送付する。", None, "受講料の返金申請は講座の終了後に受け付けます。"),
    ("配送完了の連絡は登録済みの携帯番号に行います。", None, "商品の配送先を変更する場合は事務局にご連絡ください。"),
    ("障害が解消したら履歴を管理画面に記録してください。", None, "管理画面の障害通知を定期的に確認してください。"),
    ("安全管理の委員会は四半期ごとに開催する。", None, "安全管理の統計は年次報告書に掲載します。"),
]

VALIDATION = [
    ("職場で負傷した場合は直ちに管理者に届け出る。", "勤務中にけがをしたら、速やかに責任者へ知らせてください。", "職場の衛生状況を毎月確認する。"),
    ("申請が受理されたら一週間以内に結果を通知する。", "受け付けた申し込みの審査結果は七日以内にお知らせします。", "申請内容は翌年度の統計に反映します。"),
    ("業務で得た個人情報は契約終了後に消去する。", "委託期間が終わったら、仕事中に取得した個人データを削除してください。", "個人情報の利用には本人から同意を得る。"),
    ("新しい口座の開設には本人確認書類の提示が必要です。", "口座を新規に作る際は、身元を証明する書類を見せてください。", "登録してある振込先の口座番号を確認してください。"),
    ("館内の照明は午後九時に消灯する。", "館内の照明は午後十時に消灯する。", "館内の案内放送は営業終了の前に行います。"),
    ("利用者への案内は来週の月曜日に送信する。", "利用者への案内は来週の月曜日に公開する。", "利用者名簿を事務所に保管する。"),
    ("入館証を紛失した場合は受付に届け出てください。", None, "退館するときは入館証を受付へ返却してください。"),
    ("勤務表に記入漏れを見つけた場合は総務に連絡する。", None, "総務は勤務表を月末に各部署へ配布する。"),
    ("契約期間中に機器が故障した場合は無償で修理します。", None, "契約期間中に機器の性能を年に一度点検します。"),
    ("取得したアンケートの回答は匿名化して保存する。", None, "アンケートの集計結果を来月の会議で公開する。"),
    ("月末に店舗ごとの売上を集計して共有する。", None, "店舗ごとの販売目標は年度初めに設定する。"),
    ("健康診断を受診したら結果を管理部門に提出する。", None, "健康診断の受診日を変更したい方は管理部門に相談してください。"),
]


FOLLOW_UP = [
    ("交通系カードを紛失した場合は速やかに駅の係員に知らせてください。", "乗車用カードが見当たらないときは、すぐ最寄り駅の担当者に伝えてください。", "交通系カードの残高が足りないときは券売機でチャージしてください。"),
    ("空調の工事が完了したら作業報告書を設備担当に提出する。", "冷暖房の施工が終わった際は作業記録を施設管理者へ渡す。", "空調に異音が発生した場合は利用を中断してください。"),
    ("請求書を受け取った場合は翌月の十五日までに銀行振込で支払う。", "請求書を受け取った場合は翌月の二十五日までに銀行振込で支払う。", "請求書に振込先の記載がない場合は発行元へ連絡してください。"),
    ("来客が到着したら会議室まで案内してください。", "訪問者が受付に着いたら打ち合わせ用の部屋にお連れください。", "来客は駐車許可証を受付でお受け取りください。"),
    ("自転車の鍵を紛失した場合は管理室に届け出てください。", None, "自転車を処分する際は鍵を管理室に返却してください。"),
    ("作業中に薬品が手に付着したら流水で手を洗ってください。", None, "作業が終わったら使用した薬品を所定の棚へ戻してください。"),
    ("倉庫の温度が基準を超えた場合は警報を解除せずに原因を確認する。", None, "倉庫に到着したらまず保管棚の汚れを拭き取る。"),
    ("入館予約をキャンセルする場合は担当者にメールを送ってください。", None, "入館予約が確定した場合は受付で身分証を提示してください。"),
]


HOLDOUT = [
    ("棚卸しが完了したら結果を翌営業日までに経理課へ提出する。", "在庫の確認が済んだら二営業日以内に集計結果を会計部門に渡してください。", "棚卸し表は各売場の責任者が保管します。"),
    ("会議の日程が決まった場合は出席予定者に案内を送付する。", "打ち合わせの日時が確定した際は、参加する方にお知らせを送ってください。", "会議室の定員は各部屋の入口に掲示します。"),
    ("取材の依頼は電子メールで広報部門へお送りください。", "メディアからのお問い合わせは広報担当がメールで受け付けます。", "広報部門は毎月社内報を発行しています。"),
    ("展示品の搬出が終わったら会場管理者に完了時刻を報告する。", "展示物の運び出しが済んだときは、終了した時刻を施設の担当者に伝えてください。", "展示品の搬入口は建物の西側にあります。"),
    ("貸出用の傘が破損した場合はサービスカウンターで交換してください。", None, "貸出用の傘を利用する際はサービスカウンターで番号札を受け取ってください。"),
    ("研修の予約を取り消した場合は研修事務局に電話してください。", None, "研修に遅刻する際は到着予定時刻を研修事務局に知らせてください。"),
    ("発送前に宛名の誤りを見つけたら配送ラベルを印刷し直してください。", None, "荷物の発送が完了したら配送ラベルの控えを台帳に貼ってください。"),
    ("展示室の利用者数を閉館後に集計する。", None, "展示室の利用時間を案内板でお知らせします。"),
]

CLAUSE_VALIDATION = [
    ("事務室が閉まっている場合は夜間受付に書類を預けてください。", "窓口の業務が終了しているときは、当直担当者に資料を渡してください。", "事務室を出るときは夜間受付で鍵を受け取ってください。"),
    ("講演の録画が始まったら会場内の照明を暗くしてください。", "登壇者の撮影を開始する際は、室内の明かりを落としてください。", "講演の質疑が始まったら会場内のマイクを配ってください。"),
    ("図書の返却が遅れる場合は七日以内に図書館に連絡してください。", "本を期限までに戻せないときは、三日以内に図書室へ知らせてください。", "図書を予約する場合は貸出窓口で利用証を提示してください。"),
    ("発送品の組み立てが済んだら検品票に担当者名を記入してください。", "配送する製品の組み立てが完了した場合は、確認用紙に作業者の氏名を書いてください。", "発送品の数量が異なるときは検品票を印刷し直してください。"),
    ("受付から整理券を受け取った場合は待合室の椅子でお待ちください。", None, "受付で診察が終わったら待合室の椅子を消毒してください。"),
    ("映写機から煙が出た場合は映写室の主電源を切ってください。", None, "映写機の清掃を終えたら映写室の主電源を入れてください。"),
    ("宿泊先を変更した場合は旅行会社に差額を支払ってください。", None, "宿泊を取り消すときは旅行会社から返金を受けてください。"),
    ("購入した備品が届いたら倉庫の棚に保管してください。", None, "不要になった備品は清掃後に倉庫から搬出してください。"),
    ("検査に合格した部品は緑色のケースに収めてください。", "試験を通過したパーツは緑の箱に収納してください。", "検査に必要な工具は棚の上段に置いてください。"),
    ("配送状況は送り状の番号を使って確認できます。", None, "配送の受取日時は発送通知から変更できます。"),
]

PARAGRAPH_VALIDATION = [
    ("当日の受付が終了した場合は入口の照明を消してください。", "当日の受付が終了した場合は入口の照明を点けてください。", "当日の受付を開始する場合は入口に受付時間を掲示してください。"),
    ("記録の保存期限を過ぎた場合は管理担当へ廃棄を申請してください。", "記録の保管期間が満了したときは管理責任者に処分の申請をしてください。", "記録の開示請求を受け付けた場合は管理担当から回答を受け取ってください。"),
    ("受講証を受け取った場合は本人確認のため教室の入口で提示してください。", "仮の受講証を発行した場合は本人確認のため教室の入口で回収してください。", "受講証の再発行は研修の翌日まで受け付けます。"),
    ("端末の点検が終わった場合は保守担当者に結果を報告してください。", "端末の点検が終わった場合は保守担当者に写真を送付してください。", "端末を持ち出す場合は保守担当者に貸出簿を提出してください。"),
    ("明細の記載に誤りを見つけた場合は経理課で訂正を依頼してください。", "明細に誤記が見つかったときは、会計担当に修正を申し出てください。", "明細が印刷された場合は経理課から封筒を受け取ってください。"),
    ("実験が完了した場合は共同研究室の機材を棚へ戻してください。", None, "実験の申請が通った場合は共同研究室で利用時間を予約してください。"),
    ("定期券を紛失したときは駅の窓口に紛失届を出してください。", None, "定期券の購入を希望する場合は駅の窓口で申込書を受け取ってください。"),
    ("会議を欠席する場合は総務課に会議資料の送付を依頼してください。", None, "会議が中止になった場合は総務課に会議室の鍵を返却してください。"),
    ("診察を終えた場合は会計窓口で領収書を受け取ってください。", None, "診察を予約した場合は会計窓口で申込票を記入してください。"),
    ("講習中に携帯電話の電源を入れることはできません。", None, "講習で使う携帯電話の充電には専用ケーブルが必要です。"),
]


ACTION_FORM_VALIDATION = [
    ("参加申請を受け付けた場合は登録料を徴収する。", "参加の申し込みを受理した際は登録料を徴収します。", "参加資格を確認した場合は申請書を返却してください。"),
    ("館内案内が始まった場合は正面のロビーでお待ちください。", "館内の案内が始まったときは入口のホールでお待ちください。", "館内案内が終了した場合は正面のロビーでお会計ください。"),
    ("入金を確認した場合は経理担当が受領を通知します。", "入金を確認した場合は経理担当が領収書を発行する。", "入金が遅延した場合は経理担当が取引を保留します。"),
    ("初回の予約を取った場合は当日に身分証明書をご提示ください。", "最初の予約が取れたときは利用日に本人確認書類を提示してください。", "予約をキャンセルした場合は受付番号を削除してください。"),
    ("配送先を変更した場合は確認票を印刷する。", "荷物の届け先を変更したときは確認用の用紙を出力してください。", "配送予定を変更した場合は古い伝票を破棄する。"),
    ("貸出期限を過ぎた場合は窓口で延長を申請する。", None, "貸出手続きが終わった場合は窓口で利用証を提示してください。"),
    ("面談番号を受け取った場合はロビーでお待ちください。", None, "面談が終了した場合はロビーで結果をお伝えください。"),
    ("購買申請が差し戻された場合は担当部署へ資料を返却します。", None, "購買申請が承認された場合は担当部署へ発注内容を通知します。"),
    ("原本の確認が終わった場合は保管庫に書類を収納する。", None, "原本の更新が必要な場合は保管庫に入る前に受付で鍵をお受け取りください。"),
    ("工事の見積もりが出た場合は申請書に内訳を転記してください。", None, "工事が完了した場合は申請書に検査日を記入する。"),
]


MIXED_CONDITION_VALIDATION = [
    ("配送が完了した場合は受付票を保管してください。", "配送完了後も受付票を保管してください。", "配送状況は管理画面で確認してください。"),
    ("総務課へ出張申請書を提出してください。", "出張の予定が決まった場合は総務課に申請書を提出してください。", "総務課へ出張経費の目安を問い合わせてください。"),
    ("倉庫の棚番号を一覧表に記録してください。", "新しい棚を追加した場合は棚番号を一覧に記録してください。", "倉庫の棚番号を現場で確認してください。"),
    ("請求書の誤りを見つけたら取引先に修正を依頼してください。", "請求書に誤りがあるときは取引先に再発行を依頼してください。", "請求書の記載項目を取引先に説明してください。"),
    ("初回の会議の日程が決まった場合は出席者に資料を配布します。", "初回会議の日程確定後に参加者へ資料を配布する。", "初回の会議で参加者からアンケートを回収します。"),
    ("入荷を確認した場合は受領票を受付で保管してください。", None, "入荷時刻を受付に電話で通知してください。"),
    ("貸出期間に誤りがある場合は台帳の記載を訂正してください。", None, "貸出期間の変更を台帳で確認してください。"),
    ("契約書を回収した場合は管理部の書庫に原本を保管します。", None, "契約書の変更履歴を管理部の端末で印刷します。"),
    ("備品を返却した場合は倉庫の棚から番号札を外してください。", None, "返却された備品の番号札を倉庫の端末で照合してください。"),
    ("登録内容が変わった場合は担当者に変更をお伝えください。", None, "担当者の登録情報を管理画面で削除してください。"),
]


EVALUATION_SETS = [
    ("calibration", CALIBRATION),
    ("validation", VALIDATION),
    ("follow-up", FOLLOW_UP),
    ("holdout", HOLDOUT),
    ("clause validation", CLAUSE_VALIDATION),
    ("paragraph validation", PARAGRAPH_VALIDATION),
    ("action form validation", ACTION_FORM_VALIDATION),
    ("mixed condition validation", MIXED_CONDITION_VALIDATION),
]


def write_docx(path, lines):
    document = Document()
    for line in lines:
        document.add_paragraph(line)
    document.save(path)


def write_pptx(path, lines):
    deck = Presentation()
    slide = deck.slides.add_slide(deck.slide_layouts[6])
    shape = slide.shapes.add_textbox(Inches(1), Inches(1), Inches(8), Inches(5))
    for index, line in enumerate(lines):
        paragraph = shape.text_frame.add_paragraph() if index else shape.text_frame.paragraphs[0]
        paragraph.text = line
    deck.save(path)


def write_xlsx(path, lines):
    workbook = Workbook()
    for line in lines:
        workbook.active.append([line])
    workbook.save(path)


def paragraph_pairs(changes):
    return [(change["old_text"], change["new_text"]) for change in changes
            if change["kind"] == "changed"]


def docx_pairs(diff):
    return paragraph_pairs(block for block in diff["blocks"] if block["block"] == "paragraph")


def pptx_pairs(diff):
    return paragraph_pairs(paragraph for slide in diff["slides"] for shape in slide["shapes"]
                           for paragraph in shape["paragraphs"])


def xlsx_pairs(diff):
    return [(cell["old_value"], cell["new_value"]) for sheet in diff["sheets"]
            for cell in sheet["cell_changes"] if cell["old_address"] and cell["new_address"]]


def fixtures():
    old_lines, new_lines = [], []
    cases = [case for _, group in EVALUATION_SETS for case in group]
    for index, (old, revision, insertion) in enumerate(cases):
        anchor = f"Section {index:03d}"
        old_lines.extend([anchor, old])
        alternatives = [revision or f"New item for section {index:03d}", insertion]
        if index % 2:
            alternatives.reverse()
        new_lines.extend([anchor, *alternatives])
    return old_lines + ["End of document"], new_lines + ["End of document"]


def report(label, pairs, cases):
    revisions = {old: revision for old, revision, _ in cases}
    expected = {(old, revision) for old, revision in revisions.items() if revision is not None}
    wrong = {(old, new) for old, new in pairs if old in revisions and (old, new) not in expected}
    print(f"{label}: {len(pairs & expected)}/{len(expected)} correct, {len(wrong)} false pairs",
          flush=True)
    for old, new in sorted(wrong):
        print(f"  {old} -> {new}", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/debug"))
    args = parser.parse_args()
    old_lines, new_lines = fixtures()
    with TemporaryDirectory() as temp:
        for extension, binary, write, read in [
            ("docx", "jade-docx-diff", write_docx, docx_pairs),
            ("pptx", "pptx-diff", write_pptx, pptx_pairs),
            ("xlsx", "xlsx-diff", write_xlsx, xlsx_pairs),
        ]:
            old_path = Path(temp) / f"old.{extension}"
            new_path = Path(temp) / f"new.{extension}"
            write(old_path, old_lines)
            write(new_path, new_lines)
            for flags in [[], ["--ruri-30m"]]:
                result = subprocess.run(
                    [args.bin_dir / binary, *flags, old_path, new_path],
                    stdout=subprocess.PIPE, check=False,
                )
                if result.returncode not in (0, 1) or not result.stdout:
                    raise RuntimeError(f"{binary} {flags} failed with status {result.returncode}")
                pairs = set(read(json.loads(result.stdout)))
                label = f"{extension} {flags[0] if flags else 'default'}"
                for name, cases in EVALUATION_SETS:
                    report(f"{label} {name}", pairs, cases)


if __name__ == "__main__":
    main()
