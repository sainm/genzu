"""Record an independent one-book reading session locally, without awarding acceptance."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import time
import zipfile

QUESTIONS = {
    'roller': {
        'business': (
            '編集者ごとに、可能な依頼と公開の可否はどう違いますか。',
            '日時を指定しない場合、ちょうど60秒後、61秒後の三つの結果は何ですか。',
            '公開操作でエラーが出た直後、何を確認してからやり直しますか。'),
        'technical': (
            '画面の公開要求から記事の保存先まで、どの処理と項目を通りますか。',
            '予約の判定と再集計がどの時点で行われるかを確認できますか。',
            '書込み確定前と確定後の例外では何が違い、どう回帰試験しますか。')
    },
    'petclinic': {
        'business': (
            '誰のどのペットへの登録かを照合する手順は何ですか。',
            '日付、内容の空白、文字数で登録できない条件は何ですか。',
            '登録成功時の変化と、応答が途切れた際の対応を説明できますか。'),
        'technical': (
            '画面が呼ぶ登録先と、受付処理が確認する識別子は何ですか。',
            '既定構成と別の永続化方式で、更新先、採番、トランザクションはどう異なりますか。',
            '失敗時の通知はどこを通り、保存結果をどう確認しますか。')
    }
}
BOOK = {'business': 'business-spec.md', 'technical': 'technical-design.md'}


def session(folder, role, reader):
    info = json.loads((folder / 'summary.json').read_bytes())
    blob = (folder / 'draft.zip').read_bytes()
    if hashlib.sha256(blob).hexdigest() != info['packageSha256']:
        raise ValueError('Draft ZIP changed after replay')
    reader = reader.strip()
    if not reader:
        raise ValueError('Reader alias required')
    for existing in folder.glob('reader-*.json'):
        if json.loads(existing.read_bytes())['reader'] == reader:
            raise ValueError('Use different readers for the two books')
    output = folder / ('reader-' + role + '.json')
    if output.exists():
        raise FileExistsError(output)
    with zipfile.ZipFile(io.BytesIO(blob)) as archive:
        text = archive.read(BOOK[role]).decode('utf8')
    questions = QUESTIONS[info['case']][role]
    print('他方の設計書・原文・解答を参照せず、この一冊だけで回答してください。')
    input('準備ができたら Enter で計時開始: ')
    start = time.monotonic()
    print(text)
    answers = []
    for q in questions:
        answer = ''
        while not answer:
            answer = input(q + '\n回答と章番号、または「不足: 理由」: ').strip()
        answers.append(dict(question=q, answer=answer))
    seconds = time.monotonic() - start
    result = dict(reader=reader, book=BOOK[role], runId=info['runId'], packageSha256=info['packageSha256'],
                  answers=answers, elapsedSeconds=round(seconds, 2), elapsedMinutes=round(seconds / 60, 2),
                  semanticAcceptance='not_assessed')
    with output.open('x', encoding='utf8') as stream:
        json.dump(result, stream, indent=2, ensure_ascii=False)
    print('記録:', output, '読解と回答:', result['elapsedMinutes'], '分。意味判定は別途実施してください。')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('folder', type=Path)
    parser.add_argument('role', choices=BOOK)
    parser.add_argument('alias')
    args = parser.parse_args()
    session(args.folder, args.role, args.alias)
